use super::*;
use crate::integrations::evolution::{self, Inbound};
use axum::body::Bytes;
use axum::extract::Query;
use axum::http::HeaderMap;
use base64::Engine;
use serde_json::json;

/// Grava o evento mínimo (o próprio registro é o trabalho pendente) antes de responder.
/// Remetentes sem vínculo nem desafio são descartados sem guardar conteúdo.
async fn ingest(st: &AppState, m: Inbound) -> Result<bool> {
    let linking = m
        .body
        .as_deref()
        .is_some_and(|b| b.trim().to_lowercase().starts_with("vincular "));
    let res = sqlx::query(
        "INSERT INTO inbound_events (instance,chat_id,external_id,phone,kind,body,media)
         SELECT $1,$2,$3,$4,$5,$6,$7 WHERE
           EXISTS (SELECT 1 FROM phone_links l JOIN members m ON m.household_id=l.household_id AND m.user_id=l.user_id AND m.active
                   WHERE l.instance=$1 AND l.phone=$4 AND l.revoked_at IS NULL)
           OR ($8 AND EXISTS (SELECT 1 FROM phone_challenges WHERE instance=$1 AND phone=$4 AND used_at IS NULL AND expires_at > now()))
         ON CONFLICT (instance,chat_id,external_id) DO NOTHING",
    )
    .bind(&m.instance)
    .bind(&m.chat_id)
    .bind(&m.external_id)
    .bind(&m.phone)
    .bind(m.kind)
    .bind(&m.body)
    .bind(&m.media)
    .bind(linking)
    .execute(&st.db)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn evolution_webhook(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = st.cfg.webhook_secret.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let sent = headers
        .get("x-webhook-secret")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !same(sent, secret) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match evolution::parse_webhook(&value, &st.cfg.instance) {
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
        Ok(None) => Json(json!({"accepted": false})).into_response(),
        Ok(Some(message)) => match ingest(&st, message).await {
            Ok(accepted) => Json(json!({"accepted": accepted})).into_response(),
            // 5xx permite que a Evolution tente novamente.
            Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        },
    }
}

#[derive(Template)]
#[template(path = "simulator.html")]
struct SimulatorTemplate {
    p: Page,
    phones: Vec<(String, String)>,
    selected: String,
    messages: Vec<String>,
    max_bytes: usize,
    status: String,
}

/// Telefones desta casa que o usuário pode simular (vinculados ou aguardando vínculo).
async fn phones(st: &AppState, house: &House) -> Result<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT DISTINCT x.phone, u.name FROM (
            SELECT phone, user_id, household_id FROM phone_links WHERE revoked_at IS NULL AND instance=$4
            UNION ALL SELECT phone, user_id, household_id FROM phone_challenges WHERE used_at IS NULL AND expires_at > now() AND instance=$4) x
         JOIN users u ON u.id=x.user_id WHERE x.household_id=$1 AND ($2 OR x.user_id=$3) ORDER BY u.name",
    )
    .bind(house.actor.household)
    .bind(house.admin)
    .bind(house.actor.user)
    .bind(&st.cfg.instance)
    .fetch_all(&st.db)
    .await?)
}

pub async fn simulator(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    let phones = phones(&st, &house).await?;
    let selected = Some(field(&q, "phone").to_string())
        .filter(|p| phones.iter().any(|x| &x.0 == p))
        .or_else(|| phones.first().map(|p| p.0.clone()))
        .unwrap_or_default();
    let mut messages: Vec<String> = sqlx::query_scalar("SELECT body FROM outbox WHERE phone=$1 AND instance=$2 AND body <> '' ORDER BY id DESC LIMIT 12")
        .bind(&selected)
        .bind(&st.cfg.instance)
        .fetch_all(&st.db)
        .await?;
    messages.reverse();
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM inbound_events WHERE phone=$1 AND status='pending'",
    )
    .bind(&selected)
    .fetch_one(&st.db)
    .await?;
    render(SimulatorTemplate {
        p: Page::new(&house, &csrf, "Simulador (desenvolvimento)", "more", ""),
        phones,
        selected,
        messages,
        max_bytes: st.cfg.audio_max_bytes,
        status: if pending > 0 {
            "Processando… a página atualiza sozinha.".into()
        } else {
            String::new()
        },
    })
}

pub async fn simulate(
    State(st): State<AppState>,
    house: House,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let phone = field(&f, "phone").to_string();
    if !phones(&st, &house).await?.iter().any(|p| p.0 == phone) {
        return Err(AppError::Forbidden);
    }
    let text = field(&f, "text");
    if text.is_empty() || text.len() > 1000 {
        return Err(AppError::invalid("Escreva uma mensagem."));
    }
    let audio = field(&f, "as") == "audio";
    let fixture = json!({"event": "messages.upsert", "instance": st.cfg.instance, "data": {
        "key": {"remoteJid": format!("{phone}@s.whatsapp.net"), "fromMe": false, "id": format!("SIM-{}", Uuid::new_v4())},
        "message": if audio { json!({"audioMessage": {"seconds": 3}}) } else { json!({"conversation": text}) }}});
    let mut message = evolution::parse_webhook(&fixture, &st.cfg.instance)
        .map_err(AppError::invalid)?
        .ok_or(AppError::NotFound)?;
    if audio {
        // Transcrição simulada, identificada no fixture; só existe com SIMULATOR=true.
        if let Some(m) = message.media.as_mut() {
            m["simulatedTranscript"] = json!(text);
        }
    }
    ingest(&st, message).await?;
    Ok(Redirect::to(&format!("/dev/simulator?phone={phone}")).into_response())
}

/// Simulador: recebe o arquivo como corpo da requisição (token CSRF no cabeçalho).
pub async fn simulate_audio(
    State(st): State<AppState>,
    house: House,
    Query(q): QueryMap,
    body: axum::body::Bytes,
) -> Result<Response> {
    let phone = field(&q, "phone").to_string();
    if !phones(&st, &house).await?.iter().any(|p| p.0 == phone) {
        return Err(AppError::Forbidden);
    }
    if body.is_empty() {
        return Err(AppError::invalid("Escolha um arquivo de áudio."));
    }
    let fixture = json!({"event": "messages.upsert", "instance": st.cfg.instance, "data": {
        "key": {"remoteJid": format!("{phone}@s.whatsapp.net"), "fromMe": false, "id": format!("SIM-{}", Uuid::new_v4())},
        "message": {"audioMessage": {}}}});
    let mut message = evolution::parse_webhook(&fixture, &st.cfg.instance)
        .map_err(AppError::invalid)?
        .ok_or(AppError::NotFound)?;
    if let Some(m) = message.media.as_mut() {
        m["simulatorAudio"] = json!(base64::engine::general_purpose::STANDARD.encode(&body));
    }
    ingest(&st, message).await?;
    Ok(axum::http::StatusCode::NO_CONTENT.into_response())
}
