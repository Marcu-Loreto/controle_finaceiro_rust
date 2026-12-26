//! Webhook, conversa, outbox, áudio (adaptadores contra servidores simulados) e idempotência.
mod common;
use casa_em_dia::{AppState, chat::dialog, jobs};
use common::*;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

const PHONE: &str = "5511999990000";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn event(jid: &str, id: &str, from_me: bool, message: Value) -> Value {
    json!({"event": "messages.upsert", "instance": "casa", "data": {"key": {"remoteJid": jid, "fromMe": from_me, "id": id}, "message": message}})
}

async fn hook(app: &App, secret: &str, body: &Value) -> (u16, String) {
    let r = reqwest::Client::new()
        .post(format!("{}/webhooks/evolution", app.url))
        .header("x-webhook-secret", secret)
        .json(body)
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

async fn drain(st: &AppState) {
    while jobs::process_next_event(st).await.unwrap() {}
}

async fn replies_after(app: &App, last: i64) -> String {
    let rows: Vec<String> = sqlx::query_scalar("SELECT body FROM outbox WHERE id > $1 ORDER BY id")
        .bind(last)
        .fetch_all(&app.st.db)
        .await
        .unwrap();
    rows.join("\n---\n")
}

/// Envia um texto pelo webhook, processa e devolve as respostas geradas.
async fn say(app: &App, phone: &str, text: &str) -> String {
    let last = count(app, "SELECT COALESCE(max(id),0) FROM outbox").await;
    let id = format!("M{}", SEQ.fetch_add(1, Ordering::SeqCst));
    let (status, _) = hook(
        app,
        SECRET,
        &event(
            &format!("{phone}@s.whatsapp.net"),
            &id,
            false,
            json!({"conversation": text}),
        ),
    )
    .await;
    assert_eq!(status, 200);
    drain(&app.st).await;
    replies_after(app, last).await
}

async fn link(app: &App, p: &Person, phone: &str) {
    let jid_phone = casa_em_dia::household::normalize_phone(phone).unwrap();
    let page = p
        .web
        .post(
            "/settings/phone",
            &[("user", &p.id.to_string()), ("phone", phone)],
        )
        .await
        .body;
    let code = page.split("VINCULAR ").nth(1).expect("código")[..6].to_string();
    assert!(say(app, &jid_phone, "VINCULAR 000000").await.is_empty() || code == "000000");
    let r = say(app, &jid_phone, &format!("VINCULAR {code}")).await;
    let errors: Vec<(String, i32, Option<String>)> =
        sqlx::query_as("SELECT status, attempts, last_error FROM inbound_events ORDER BY id")
            .fetch_all(&app.st.db)
            .await
            .unwrap();
    assert!(r.contains("vinculado"), "resposta {r:?} eventos {errors:?}");
}

async fn txs(app: &App) -> i64 {
    count(app, "SELECT count(*) FROM transactions").await
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn webhook_rejects_untrusted_and_deduplicates() {
    let app = spawn().await;
    let p = owner(&app, "Ana").await;
    link(&app, &p, "11999990000").await;
    let before = count(&app, "SELECT count(*) FROM inbound_events").await;
    let msg = json!({"conversation": "saldo"});
    let jid = format!("{PHONE}@s.whatsapp.net");
    assert_eq!(
        hook(&app, "errado", &event(&jid, "A", false, msg.clone()))
            .await
            .0,
        401
    );
    assert_eq!(hook(&app, SECRET, &json!({"event": "x"})).await.0, 400);
    for e in [
        event(&jid, "B", true, msg.clone()),
        event("12036@g.us", "C", false, msg.clone()),
        event("status@broadcast", "D", false, msg.clone()),
        event("abc@lid", "E", false, msg.clone()),
        event("5511888887777@s.whatsapp.net", "F", false, msg.clone()),
    ] {
        let (status, body) = hook(&app, SECRET, &e).await;
        assert_eq!((status, body.contains("false")), (200, true));
    }
    assert_eq!(
        count(&app, "SELECT count(*) FROM inbound_events").await,
        before
    );
    drain(&app.st).await;
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM outbox WHERE phone='5511888887777'"
        )
        .await,
        0
    );

    // Três entregas do mesmo evento, confirmação, reinício do worker: exatamente um lançamento.
    let e = event(
        &jid,
        "GASTO",
        false,
        json!({"conversation": "Gastei 250 reais de gasolina no Pix"}),
    );
    for _ in 0..3 {
        assert_eq!(hook(&app, SECRET, &e).await.0, 200);
    }
    drain(&app.st).await;
    assert_eq!(count(&app, "SELECT count(*) FROM drafts").await, 1);
    assert_eq!(txs(&app).await, 0, "nada antes de confirmar");
    assert!(say(&app, PHONE, "1").await.starts_with("Salvo"));
    let restarted = AppState::connect((*app.st.cfg).clone()).await.unwrap();
    drain(&restarted).await;
    hook(&app, SECRET, &e).await;
    drain(&restarted).await;
    say(&app, PHONE, "confirmar").await;
    assert_eq!(txs(&app).await, 1);
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM inbound_events WHERE body IS NOT NULL OR media IS NOT NULL"
        )
        .await,
        0,
        "conteúdo não é retido"
    );
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn required_conversation_examples() {
    let app = spawn().await;
    let p = owner(&app, "Bia").await;
    link(&app, &p, "11999990000").await;

    let r = say(&app, PHONE, "Gastei 250 reais de gasolina no Pix").await;
    assert!(
        r.contains("R$ 250,00") && r.contains("gasolina") && r.contains("1 confirmar"),
        "{r}"
    );
    assert!(
        say(&app, PHONE, "Cancelar")
            .await
            .contains("Nada foi gravado")
    );
    assert_eq!(txs(&app).await, 0);

    assert!(
        say(&app, PHONE, "supermercado 380")
            .await
            .contains("Como foi o pagamento")
    );
    let r = say(&app, PHONE, "Pix").await;
    assert!(r.contains("R$ 380,00") && r.contains("Confira"), "{r}");
    let r = say(&app, PHONE, "quanto gastamos no supermercado?").await;
    assert!(
        r.contains("Família") && r.contains("continua em andamento"),
        "consulta não perde o rascunho: {r}"
    );
    assert!(
        say(&app, PHONE, "gastei 10 de lanche no pix")
            .await
            .contains("MANTER")
    );
    assert!(say(&app, PHONE, "manter").await.contains("R$ 380,00"));
    assert!(say(&app, PHONE, "2").await.contains("corrigir"));
    let r = say(&app, PHONE, "390").await;
    assert!(
        r.contains("R$ 390,00") && r.contains("1 confirmar"),
        "correção exige nova confirmação: {r}"
    );
    assert_eq!(txs(&app).await, 0);
    assert!(say(&app, PHONE, "1").await.starts_with("Salvo"));
    assert_eq!(txs(&app).await, 1);

    let r = say(
        &app,
        PHONE,
        "Ontem abasteci o carro e gastei duzentos e oitenta reais no crédito",
    )
    .await;
    assert!(
        r.contains("Cadastre um cartão") && r.contains("https://casa.exemplo/cards"),
        "{r}"
    );
    say(&app, PHONE, "cancelar").await;
    p.web
        .ok(
            "/cards",
            &[("nickname", "Azul"), ("closing", "10"), ("due", "17")],
        )
        .await;
    p.web
        .ok(
            "/cards",
            &[("nickname", "Verde"), ("closing", "1"), ("due", "8")],
        )
        .await;
    assert!(
        say(
            &app,
            PHONE,
            "Ontem abasteci o carro e gastei duzentos e oitenta reais no crédito"
        )
        .await
        .contains("Em qual cartão")
    );
    let r = say(&app, PHONE, "azul").await;
    let yesterday = casa_em_dia::dates::br(casa_em_dia::dates::today().pred_opt().unwrap());
    assert!(
        r.contains("R$ 280,00")
            && r.contains(&yesterday)
            && r.contains("Azul")
            && r.contains("gasolina"),
        "{r}"
    );
    say(&app, PHONE, "confirmar").await;
    assert_eq!(count(&app, "SELECT count(*) FROM transactions WHERE payment_method='credito' AND invoice_id IS NOT NULL").await, 1);

    let r = say(&app, PHONE, "Recebi 5 mil de salário").await;
    assert!(r.contains("Receita: R$ 5.000,00"), "{r}");
    say(&app, PHONE, "1").await;

    let r = say(
        &app,
        PHONE,
        "Quanto gastei de gasolina em novembro de 2025?",
    )
    .await;
    assert!(
        r.contains("Bia · gasolina · novembro de 2025") && r.contains("R$ 0,00"),
        "{r}"
    );
    let r = say(&app, PHONE, "Quanto gastamos no supermercado?").await;
    assert!(
        r.contains("Família · supermercado") && r.contains("R$ 390,00"),
        "{r}"
    );
    for q in ["Saldo", "resumo", "comprometimento"] {
        let r = say(&app, PHONE, q).await;
        assert!(
            r.contains("Entradas: R$ 5.000,00") && r.contains("Saldo projetado") && r.contains('%'),
            "{q}: {r}"
        );
    }
    assert!(say(&app, PHONE, "Contas a pagar").await.contains("Família"));
    assert!(
        say(&app, PHONE, "últimos gastos")
            .await
            .contains("Supermercado")
    );
    assert!(
        say(&app, PHONE, "gastos no cartão")
            .await
            .contains("R$ 280,00")
    );
    for q in ["Dashboard", "painel"] {
        let r = say(&app, PHONE, q).await;
        assert!(
            r.contains("https://casa.exemplo/dashboard") && !r.contains(PHONE),
            "{r}"
        );
    }
    let r = say(&app, PHONE, "Relatório de gasolina deste mês").await;
    assert!(
        r.contains("/reports?month=") && r.contains("category="),
        "{r}"
    );
    for q in ["Menu", "ajuda"] {
        assert!(say(&app, PHONE, q).await.contains("Posso ajudar"));
    }
    assert!(
        say(&app, PHONE, "xyz qualquer coisa")
            .await
            .contains("Não entendi")
    );
    for path in [
        "/reports",
        "/expenses",
        "/income",
        "/budget",
        "/cards",
        "/settings",
        "/transactions",
        "/goals",
        "/dashboard",
    ] {
        assert_eq!(p.web.get(path).await.status, 200, "{path}");
    }
    assert_eq!(txs(&app).await, 3);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn expiry_concurrency_revocation_and_multiple_households() {
    let app = spawn().await;
    let p = owner(&app, "Caio").await;
    link(&app, &p, "11999990000").await;

    // Expiração pelo prazo durável e pelo TTL do Redis.
    say(&app, PHONE, "gastei 10 de lanche no pix").await;
    sqlx::query(
        "UPDATE drafts SET expires_at = now() - interval '1 second' WHERE state='awaiting'",
    )
    .execute(&app.st.db)
    .await
    .unwrap();
    assert!(say(&app, PHONE, "1").await.contains("expirou"));
    say(&app, PHONE, "gastei 11 de lanche no pix").await;
    let mut redis = app.st.redis.clone().expect("Redis de teste");
    let key = format!("casa:conv:{}:casa:{PHONE}", p.house);
    let ttl: i64 = redis::cmd("TTL")
        .arg(&key)
        .query_async(&mut redis)
        .await
        .unwrap();
    assert!((590..=600).contains(&ttl), "TTL {ttl}");
    let _: () = redis::cmd("DEL")
        .arg(&key)
        .query_async(&mut redis)
        .await
        .unwrap();
    assert!(say(&app, PHONE, "1").await.contains("expirou"));
    assert_eq!(txs(&app).await, 0);

    // Duas confirmações simultâneas.
    say(&app, PHONE, "gastei 12 de lanche no pix").await;
    let confirm = || async {
        let mut tx = app.st.db.begin().await.unwrap();
        let out = dialog::handle(
            &app.st,
            &mut tx,
            &dialog::Contact {
                instance: "casa".into(),
                phone: PHONE.into(),
            },
            "1",
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        out.join("")
    };
    let (a, b) = tokio::join!(confirm(), confirm());
    assert_eq!(
        [&a, &b].iter().filter(|r| r.starts_with("Salvo")).count(),
        1,
        "{a} | {b}"
    );
    assert_eq!(txs(&app).await, 1);

    // Várias casas: escolha explícita antes de consultar.
    let other = owner(&app, "Dora").await;
    let page = p
        .web
        .post("/settings/invite", &[("role", "member")])
        .await
        .body;
    let token = page
        .split("/join#")
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap()
        .to_string();
    other.web.ok("/join", &[("code", &token)]).await;
    let page = other
        .web
        .ok(
            "/households/select",
            &[("household", &other.house.to_string())],
        )
        .await;
    assert_eq!(page.status, 303);
    link(&app, &other, "11777776666").await;
    let phone2 = "5511777776666";
    // Dora também vincula o mesmo número na casa de Caio (admin de lá é Caio).
    let code_page = p
        .web
        .post(
            "/settings/phone",
            &[("user", &other.id.to_string()), ("phone", "11777776666")],
        )
        .await
        .body;
    let code = code_page.split("VINCULAR ").nth(1).unwrap()[..6].to_string();
    say(&app, phone2, &format!("VINCULAR {code}")).await;
    let r = say(&app, phone2, "saldo").await;
    assert!(r.contains("mais de uma casa") && !r.contains("R$"), "{r}");
    assert!(say(&app, phone2, "1").await.contains("Saldo projetado"));

    // Revogação durante a conversa impede a confirmação.
    say(&app, PHONE, "gastei 13 de lanche no pix").await;
    let link_id: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM phone_links WHERE phone=$1 AND revoked_at IS NULL")
            .bind(PHONE)
            .fetch_one(&app.st.db)
            .await
            .unwrap();
    p.web
        .ok("/settings/revoke-phone", &[("id", &link_id.to_string())])
        .await;
    assert!(
        say(&app, PHONE, "1").await.is_empty(),
        "número revogado não recebe resposta"
    );
    assert_eq!(txs(&app).await, 1);

    // Desafio limitado por tentativas.
    let page = p
        .web
        .post(
            "/settings/phone",
            &[("user", &p.id.to_string()), ("phone", "11999990000")],
        )
        .await
        .body;
    let code = page.split("VINCULAR ").nth(1).unwrap()[..6].to_string();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    for _ in 0..5 {
        say(&app, PHONE, &format!("VINCULAR {wrong}")).await;
    }
    assert!(
        say(&app, PHONE, &format!("VINCULAR {code}"))
            .await
            .is_empty()
    );
}

/// Evolution e whisper-server simulados: exercitam os adaptadores reais por HTTP.
async fn fake_services(
    sent: Arc<Mutex<Vec<Value>>>,
    transcript: Arc<Mutex<Option<String>>>,
) -> String {
    use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
    use base64::Engine;
    let wav = {
        let pcm = vec![0u8; 32_000];
        let mut w = b"RIFF".to_vec();
        w.extend((36 + pcm.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        for v in [16u32, 0x0001_0001, 16_000, 32_000, 0x0010_0002] {
            w.extend(v.to_le_bytes());
        }
        w.extend(b"data");
        w.extend((pcm.len() as u32).to_le_bytes());
        w.extend(pcm);
        w
    };
    let good = base64::engine::general_purpose::STANDARD.encode(wav);
    let bad = base64::engine::general_purpose::STANDARD.encode(b"isto nao e audio nenhum");
    let router = Router::new()
        .route(
            "/chat/getBase64FromMediaMessage/casa",
            post(move |Json(v): Json<Value>| async move {
                let invalid = v
                    .pointer("/message/message/audioMessage/mimetype")
                    .and_then(Value::as_str)
                    == Some("audio/invalido");
                Json(json!({"base64": if invalid { bad } else { good }}))
            }),
        )
        .route(
            "/message/sendText/casa",
            post(
                |State(s): State<Arc<Mutex<Vec<Value>>>>, Json(v): Json<Value>| async move {
                    let mut list = s.lock().unwrap();
                    // A primeira tentativa falha para exercitar a retentativa da outbox.
                    let first = list.is_empty();
                    list.push(v);
                    if first {
                        StatusCode::BAD_GATEWAY
                    } else {
                        StatusCode::CREATED
                    }
                },
            ),
        )
        .with_state(sent)
        .route(
            "/inference",
            post(move || async move {
                match transcript.lock().unwrap().clone() {
                    Some(t) => Ok(Json(json!({"text": t}))),
                    None => Err(StatusCode::INTERNAL_SERVER_ERROR),
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn audio_and_delivery_against_simulated_services() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let transcript = Arc::new(Mutex::new(Some(
        "gastei vinte reais de lanche no pix".to_string(),
    )));
    let url = fake_services(sent.clone(), transcript.clone()).await;
    let app = spawn_with(|c| {
        c.evolution_url = Some(url.clone());
        c.evolution_api_key = Some("chave-falsa".into());
        c.asr_http_url = Some(format!("{url}/inference"));
    })
    .await;
    let p = owner(&app, "Eli").await;
    link(&app, &p, "11999990000").await;
    let audio = |id: &str, mime: &str, secs: u64| {
        event(
            &format!("{PHONE}@s.whatsapp.net"),
            id,
            false,
            json!({"audioMessage": {"seconds": secs, "mimetype": mime}}),
        )
    };
    let run = |body: Value| {
        let app = &app;
        async move {
            let last = count(app, "SELECT COALESCE(max(id),0) FROM outbox").await;
            assert_eq!(hook(app, SECRET, &body).await.0, 200);
            drain(&app.st).await;
            replies_after(app, last).await
        }
    };
    let r = run(audio("a1", "audio/ogg", 2)).await;
    assert!(r.contains("R$ 20,00") && r.contains("lanche"), "{r}");
    say(&app, PHONE, "cancelar").await;
    assert!(
        run(audio("a2", "audio/invalido", 2))
            .await
            .contains("Pode escrever em texto")
    );
    assert!(
        run(audio("a3", "audio/ogg", 500))
            .await
            .contains("longo demais")
    );
    *transcript.lock().unwrap() = None;
    assert!(
        run(audio("a4", "audio/ogg", 2))
            .await
            .contains("Não consegui transcrever")
    );
    assert!(
        say(&app, PHONE, "menu").await.contains("Posso ajudar"),
        "texto continua funcionando sem ASR"
    );
    let unknown = event(
        "5511000000000@s.whatsapp.net",
        "a5",
        false,
        json!({"audioMessage": {"seconds": 2}}),
    );
    assert!(run(unknown).await.is_empty());

    // Entrega: a falha reagenda o envio e não refaz nada no financeiro.
    while jobs::deliver_next(&app.st).await.unwrap() {}
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM outbox WHERE status='pending' AND attempts=1"
        )
        .await,
        1
    );
    sqlx::query("UPDATE outbox SET next_attempt_at=now() WHERE status='pending'")
        .execute(&app.st.db)
        .await
        .unwrap();
    while jobs::deliver_next(&app.st).await.unwrap() {}
    assert_eq!(
        count(&app, "SELECT count(*) FROM outbox WHERE status<>'sent'").await,
        0
    );
    assert_eq!(
        count(&app, "SELECT count(*) FROM outbox WHERE body<>''").await,
        0,
        "texto enviado não é retido"
    );
    assert_eq!(txs(&app).await, 0);
    assert_eq!(sent.lock().unwrap()[0]["number"], PHONE);
}
