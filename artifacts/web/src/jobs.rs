//! Trabalho assíncrono: eventos de entrada, outbox, recorrências, alertas e limpeza.
use crate::{
    AppState,
    chat::dialog::{self, Contact},
    dates, finance,
    integrations::{asr, evolution},
    ledger, money,
};
use base64::Engine;
use chrono::{Datelike, NaiveDate, TimeZone, Timelike, Utc};
use chrono_tz::America::Sao_Paulo;
use sqlx::{Connection, PgConnection};
use tracing::Instrument;
use uuid::Uuid;

const MAX_ATTEMPTS: i32 = 5;

#[derive(sqlx::FromRow)]
struct Event {
    id: i64,
    instance: String,
    phone: String,
    kind: String,
    body: Option<String>,
    media: Option<serde_json::Value>,
}

/// Processa um evento pendente, em ordem por conversa. Retorna `false` se não houver trabalho.
/// A gravação financeira, a outbox e a marcação do evento são a mesma transação.
pub async fn process_next_event(st: &AppState) -> anyhow::Result<bool> {
    let mut tx = st.db.begin().await?;
    let event: Option<Event> = sqlx::query_as(
        "SELECT id, instance, phone, kind, body, media FROM inbound_events e
         WHERE status='pending' AND next_attempt_at <= now()
           AND NOT EXISTS (SELECT 1 FROM inbound_events p WHERE p.instance=e.instance AND p.chat_id=e.chat_id AND p.status='pending' AND p.id < e.id)
         ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(ev) = event else { return Ok(false) };
    let mut sp = tx.begin().await?;
    match respond_event(st, &mut sp, &ev).await {
        Ok(replies) => {
            for (i, body) in replies.iter().enumerate() {
                sqlx::query("INSERT INTO outbox (instance,phone,body,dedupe_key) VALUES ($1,$2,$3,$4) ON CONFLICT (dedupe_key) DO NOTHING")
                    .bind(&ev.instance)
                    .bind(&ev.phone)
                    .bind(body)
                    .bind(format!("evt:{}:{i}", ev.id))
                    .execute(&mut *sp)
                    .await?;
            }
            // O conteúdo da conversa não é mantido após o processamento.
            sqlx::query(
                "UPDATE inbound_events SET status='done', body=NULL, media=NULL WHERE id=$1",
            )
            .bind(ev.id)
            .execute(&mut *sp)
            .await?;
            sp.commit().await?;
        }
        Err(e) => {
            sp.rollback().await?;
            tracing::warn!(
                event = ev.id,
                "falha ao processar evento: {}",
                safe_error(&e)
            );
            sqlx::query(
                "UPDATE inbound_events SET attempts=attempts+1, last_error=$2,
                   status=CASE WHEN attempts+1 >= $3 THEN 'failed' ELSE 'pending' END,
                   body=CASE WHEN attempts+1 >= $3 THEN NULL ELSE body END, media=CASE WHEN attempts+1 >= $3 THEN NULL ELSE media END,
                   next_attempt_at=now() + make_interval(secs => 5 * power(2, attempts)) WHERE id=$1",
            )
            .bind(ev.id)
            .bind(safe_error(&e))
            .bind(MAX_ATTEMPTS)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

/// Erros sem dados pessoais para log e fila de falhas.
fn safe_error(e: &crate::error::AppError) -> String {
    match e {
        crate::error::AppError::Internal(inner) => match inner.downcast_ref::<sqlx::Error>() {
            Some(sqlx::Error::Database(d)) => format!("banco {}", d.code().unwrap_or_default()),
            Some(_) => "banco".into(),
            None => "interno".into(),
        },
        other => format!("{}", other.status().as_u16()),
    }
}

async fn respond_event(
    st: &AppState,
    conn: &mut PgConnection,
    ev: &Event,
) -> crate::error::Result<Vec<String>> {
    let contact = Contact {
        instance: ev.instance.clone(),
        phone: ev.phone.clone(),
    };
    let text = if ev.kind == "audio" {
        // O número do evento correlaciona os registros desta mensagem.
        let span = tracing::info_span!("asr", event = ev.id);
        match transcript(st, conn, ev).instrument(span).await? {
            Ok(Some(t)) => t,
            Ok(None) => return Ok(vec![]),
            Err(reply) => return Ok(vec![reply]),
        }
    } else {
        ev.body.clone().unwrap_or_default()
    };
    let mut replies = dialog::handle(st, conn, &contact, &text).await?;
    if ev.kind == "audio" && st.cfg.asr.show_transcript {
        if let Some(first) = replies.first_mut() {
            *first = format!("Entendi seu áudio como:\n“{}”\n\n{first}", text.trim());
        }
    }
    // No teste com arquivo, mostra o que o Whisper entendeu.
    if st.cfg.simulator
        && ev
            .media
            .as_ref()
            .is_some_and(|m| m.get("simulatorAudio").is_some())
    {
        replies.insert(0, format!("Transcrição do Whisper: “{}”", text.trim()));
    }
    Ok(replies)
}

/// `Ok(None)` = remetente desconhecido: nada é baixado nem respondido.
async fn transcript(
    st: &AppState,
    conn: &mut PgConnection,
    ev: &Event,
) -> crate::error::Result<Result<Option<String>, String>> {
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM phone_links l JOIN members m ON m.household_id=l.household_id AND m.user_id=l.user_id AND m.active
           WHERE l.instance=$1 AND l.phone=$2 AND l.revoked_at IS NULL)",
    )
    .bind(&ev.instance)
    .bind(&ev.phone)
    .fetch_one(conn)
    .await?;
    if !known {
        return Ok(Ok(None));
    }
    let media = ev.media.clone().unwrap_or_default();
    // Simulador (somente desenvolvimento): a "transcrição" vem identificada no próprio fixture.
    if st.cfg.simulator {
        if let Some(t) = media.get("simulatedTranscript").and_then(|v| v.as_str()) {
            return Ok(Ok(Some(t.to_string())));
        }
    }
    let ask_text = |why: &str| Err(format!("{why} Pode escrever em texto?"));
    // Arquivo enviado pelo simulador: passa pelo FFmpeg e Whisper reais, sem a Evolution.
    if st.cfg.simulator && !st.cfg.production {
        if let Some(data) = media.get("simulatorAudio").and_then(|v| v.as_str()) {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(anyhow::Error::from)?;
            return Ok(match asr::transcribe(&st.cfg, &bytes).await {
                Ok(t) => Ok(Some(t)),
                Err(asr::AsrError::Invalid(m)) => ask_text(m),
                Err(asr::AsrError::Unavailable) => ask_text("Não consigo ouvir áudios agora."),
                Err(asr::AsrError::Silence) => Err(SILENCE.to_string()),
                Err(asr::AsrError::Failed) => ask_text("Não consegui transcrever o áudio."),
            });
        }
    }
    if evolution::audio_seconds(&media).is_some_and(|s| s > u64::from(st.cfg.audio_max_secs)) {
        return Ok(ask_text("O áudio é longo demais."));
    }
    if !asr::available(&st.cfg) {
        return Ok(ask_text("Não consigo ouvir áudios agora."));
    }
    let Some(client) = evolution::Client::from_config(&st.cfg) else {
        return Ok(ask_text("Não consigo ouvir áudios agora."));
    };
    if st.cfg.asr.processing_notice {
        notify_processing(st, &client, ev).await?;
    }
    let started = std::time::Instant::now();
    let bytes = match client.media(&media, st.cfg.audio_max_bytes).await {
        Ok(b) => b,
        Err(e) => return Err(crate::error::AppError::Internal(e)),
    };
    if st.cfg.asr.log_metrics {
        tracing::info!(
            download_ms = started.elapsed().as_millis() as u64,
            "asr_audio_downloaded"
        );
    }
    Ok(match asr::transcribe(&st.cfg, &bytes).await {
        Ok(t) => Ok(Some(t)),
        Err(asr::AsrError::Invalid(m)) => ask_text(m),
        Err(asr::AsrError::Silence) => Err(SILENCE.to_string()),
        Err(_) if st.cfg.asr.mode == Some(asr::settings::Mode::Groq) => Err(
            "Não consegui transcrever o áudio agora. Tente de novo em instantes ou envie por texto."
                .to_string(),
        ),
        Err(_) => ask_text("Não consegui transcrever o áudio."),
    })
}

const SILENCE: &str = "Não consegui identificar claramente o conteúdo do áudio. Pode gravar novamente ou enviar sua mensagem por texto?";

/// Aviso opcional, no máximo um por mensagem. É enviado na hora, porque a fila de saída só
/// anda depois que a transcrição termina; falhar aqui não impede o processamento.
async fn notify_processing(
    st: &AppState,
    client: &evolution::Client,
    ev: &Event,
) -> crate::error::Result<()> {
    const NOTICE: &str = "Recebi seu áudio. Estou transcrevendo…";
    let first = sqlx::query("INSERT INTO outbox (instance,phone,body,dedupe_key,status) VALUES ($1,$2,'',$3,'sent') ON CONFLICT (dedupe_key) DO NOTHING")
        .bind(&ev.instance)
        .bind(&ev.phone)
        .bind(format!("evt:{}:notice", ev.id))
        .execute(&st.db)
        .await?
        .rows_affected()
        == 1;
    if first && !st.cfg.simulator && client.send_text(&ev.phone, NOTICE).await.is_err() {
        tracing::warn!("falha ao enviar o aviso de processamento");
    }
    Ok(())
}

/// Entrega uma resposta da outbox. Falha de envio nunca refaz lançamentos.
pub async fn deliver_next(st: &AppState) -> anyhow::Result<bool> {
    let client = evolution::Client::from_config(&st.cfg);
    if client.is_none() && !st.cfg.simulator {
        return Ok(false);
    }
    let mut tx = st.db.begin().await?;
    let row: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT id, phone, body FROM outbox o WHERE status='pending' AND next_attempt_at <= now()
           AND NOT EXISTS (SELECT 1 FROM outbox p WHERE p.instance=o.instance AND p.phone=o.phone AND p.status='pending' AND p.id < o.id AND p.next_attempt_at <= now())
         ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, phone, body)) = row else {
        return Ok(false);
    };
    let sent = match (&client, st.cfg.simulator) {
        // Simulador tem prioridade: nada sai da máquina e o envio fica capturado.
        (_, true) => Ok(()),
        (Some(c), false) => c.send_text(&phone, &body).await,
        (None, false) => return Ok(false),
    };
    match sent {
        Ok(()) => {
            sqlx::query("UPDATE outbox SET status='sent', attempts=attempts+1, body=CASE WHEN $2 THEN body ELSE '' END WHERE id=$1")
                .bind(id)
                .bind(st.cfg.simulator)
                .execute(&mut *tx)
                .await?;
        }
        Err(e) => {
            tracing::warn!(outbox = id, "falha de envio: {e}");
            sqlx::query(
                "UPDATE outbox SET attempts=attempts+1, last_error=$2, status=CASE WHEN attempts+1 >= $3 THEN 'failed' ELSE 'pending' END,
                   next_attempt_at=now() + make_interval(secs => 10 * power(2, attempts)) WHERE id=$1",
            )
            .bind(id)
            .bind(e.to_string())
            .bind(MAX_ATTEMPTS)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

/// Próximo instante permitido considerando o horário silencioso do membro.
pub fn after_quiet(now: chrono::DateTime<Utc>, start: u32, end: u32) -> chrono::DateTime<Utc> {
    let local = now.with_timezone(&Sao_Paulo);
    let h = local.hour();
    let quiet = if start == end {
        false
    } else if start < end {
        h >= start && h < end
    } else {
        h >= start || h < end
    };
    if !quiet {
        return now;
    }
    let mut day = local.date_naive();
    if h >= end {
        day = day.succ_opt().unwrap_or(day);
    }
    day.and_hms_opt(end, 0, 0)
        .and_then(|t| Sao_Paulo.from_local_datetime(&t).earliest())
        .map_or(now, |t| t.with_timezone(&Utc))
}

#[derive(sqlx::FromRow)]
struct Pref {
    household_id: Uuid,
    user_id: Uuid,
    notify_limit: bool,
    notify_due: bool,
    notify_overdue: bool,
    notify_deficit: bool,
    weekly: bool,
    monthly: bool,
    quiet_start: i32,
    quiet_end: i32,
}

async fn notify(
    st: &AppState,
    conn: &mut PgConnection,
    p: &Pref,
    key: String,
    message: String,
) -> anyhow::Result<u64> {
    let key = format!("{key}:{}", p.user_id);
    let res = sqlx::query("INSERT INTO notifications (id,household_id,user_id,dedupe_key,message) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (dedupe_key) DO NOTHING")
        .bind(Uuid::new_v4())
        .bind(p.household_id)
        .bind(p.user_id)
        .bind(&key)
        .bind(&message)
        .execute(&mut *conn)
        .await?;
    if res.rows_affected() == 1 {
        sqlx::query(
            "INSERT INTO outbox (instance,phone,body,dedupe_key,next_attempt_at)
             SELECT instance, phone, $3, $4 || ':' || phone, $5 FROM phone_links WHERE household_id=$1 AND user_id=$2 AND instance=$6 AND revoked_at IS NULL
             ON CONFLICT (dedupe_key) DO NOTHING",
        )
        .bind(p.household_id)
        .bind(p.user_id)
        .bind(&message)
        .bind(&key)
        .bind(after_quiet(Utc::now(), p.quiet_start as u32, p.quiet_end as u32))
        .bind(&st.cfg.instance)
        .execute(conn)
        .await?;
    }
    Ok(res.rows_affected())
}

/// Alertas opcionais por membro. Idempotente: a chave de deduplicação impede repetição.
pub async fn run_alerts(st: &AppState, today: NaiveDate) -> anyhow::Result<u64> {
    let mut conn = st.db.acquire().await?;
    let prefs: Vec<Pref> = sqlx::query_as(
        "SELECT p.* FROM preferences p JOIN members m USING (household_id,user_id) WHERE m.active",
    )
    .fetch_all(&mut *conn)
    .await?;
    let month = dates::month_start(today);
    let mut sent = 0;
    for p in prefs {
        let due: Vec<(Uuid, String, i64, NaiveDate)> = sqlx::query_as(
            "SELECT id, description, amount_cents, COALESCE(due_date,ref_date) FROM transactions
             WHERE household_id=$1 AND kind='expense' AND status='planned' AND deleted_at IS NULL AND COALESCE(due_date,ref_date) <= $2",
        )
        .bind(p.household_id)
        .bind(today + chrono::Duration::days(3))
        .fetch_all(&mut *conn)
        .await?;
        for (id, desc, amount, date) in due {
            if date >= today && p.notify_due {
                sent += notify(
                    st,
                    &mut conn,
                    &p,
                    format!("due:{id}:{date}"),
                    format!(
                        "Vencimento: {desc}, {}, em {}.",
                        money::brl(amount),
                        dates::br(date)
                    ),
                )
                .await?;
            } else if date < today && p.notify_overdue {
                sent += notify(
                    st,
                    &mut conn,
                    &p,
                    format!("overdue:{id}"),
                    format!(
                        "Atrasada: {desc}, {}, venceu em {}.",
                        money::brl(amount),
                        dates::br(date)
                    ),
                )
                .await?;
            }
        }
        if p.notify_limit {
            let over: Vec<(Uuid, String, i64, i64)> = sqlx::query_as(
                "SELECT c.id, c.name, b.limit_cents, SUM(t.amount_cents)::bigint FROM budgets b JOIN categories c ON c.id=b.category_id
                 JOIN transactions t ON t.category_id=b.category_id AND t.household_id=b.household_id AND t.kind='expense' AND t.status<>'cancelled'
                   AND t.deleted_at IS NULL AND t.ref_date BETWEEN $2 AND $3
                 WHERE b.household_id=$1 GROUP BY c.id, c.name, b.limit_cents HAVING SUM(t.amount_cents) > b.limit_cents",
            )
            .bind(p.household_id)
            .bind(month)
            .bind(dates::month_end(today))
            .fetch_all(&mut *conn)
            .await?;
            for (id, name, limit, total) in over {
                let msg = format!(
                    "Limite de {name} ultrapassado: {} de {}.",
                    money::brl(total),
                    money::brl(limit)
                );
                sent += notify(st, &mut conn, &p, format!("limit:{id}:{month}"), msg).await?;
            }
        }
        let t = finance::month_totals(&mut conn, p.household_id, today, today).await?;
        if p.notify_deficit && t.projected() < 0 {
            let msg = format!(
                "Déficit projetado em {}: {}.",
                dates::month_name(today),
                money::brl(t.projected())
            );
            sent += notify(
                st,
                &mut conn,
                &p,
                format!("deficit:{}:{month}", p.household_id),
                msg,
            )
            .await?;
        }
        if p.weekly && today.weekday() == chrono::Weekday::Mon {
            let msg = format!(
                "Resumo semanal: pagas no mês {}, a vencer {}, saldo projetado {}.",
                money::brl(t.paid),
                money::brl(t.pending_expense),
                money::brl(t.projected())
            );
            sent += notify(
                st,
                &mut conn,
                &p,
                format!("weekly:{}:{today}", p.household_id),
                msg,
            )
            .await?;
        }
        if p.monthly && today.day() == 1 {
            let prev = dates::add_months(month, -1);
            let t = finance::month_totals(&mut conn, p.household_id, prev, today).await?;
            let msg = format!(
                "Resumo de {}: recebidas {}, pagas {}, saldo realizado {}.",
                dates::month_name(prev),
                money::brl(t.received),
                money::brl(t.paid),
                money::brl(t.realized())
            );
            sent += notify(
                st,
                &mut conn,
                &p,
                format!("monthly:{}:{prev}", p.household_id),
                msg,
            )
            .await?;
        }
    }
    Ok(sent)
}

/// Rotinas periódicas; todas podem ser repetidas sem efeito duplicado.
pub async fn periodic(st: &AppState) -> anyhow::Result<()> {
    let today = dates::today();
    let mut conn = st.db.acquire().await?;
    let houses: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT household_id FROM recurrences WHERE active")
            .fetch_all(&mut *conn)
            .await?;
    for h in houses {
        let mut tx = st.db.begin().await?;
        ledger::materialize(&mut tx, h, dates::add_months(today, 1)).await?;
        tx.commit().await?;
    }
    for sql in [
        "UPDATE drafts SET state='expired' WHERE state IN ('collecting','awaiting','correcting') AND expires_at <= now()",
        "DELETE FROM drafts WHERE state NOT IN ('collecting','awaiting','correcting') AND created_at < now() - interval '30 days'",
        "UPDATE chat_contacts SET pending_text=NULL WHERE updated_at < now() - interval '10 minutes'",
        "DELETE FROM sessions WHERE expires_at < now()",
        "DELETE FROM login_attempts WHERE at < now() - interval '1 day'",
        "DELETE FROM inbound_events WHERE status <> 'pending' AND created_at < now() - interval '30 days'",
        "DELETE FROM outbox WHERE status <> 'pending' AND created_at < now() - interval '30 days'",
    ] {
        sqlx::query(sql).execute(&mut *conn).await?;
    }
    drop(conn);
    run_alerts(st, today).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::after_quiet;
    use chrono::{TimeZone, Utc};

    #[test]
    fn quiet_hours_delay_delivery() {
        // 02:00 UTC = 23:00 em São Paulo; silêncio 22h–7h libera às 07:00 (10:00 UTC).
        let night = Utc.with_ymd_and_hms(2027, 1, 5, 2, 0, 0).unwrap();
        assert_eq!(
            after_quiet(night, 22, 7),
            Utc.with_ymd_and_hms(2027, 1, 5, 10, 0, 0).unwrap()
        );
        let noon = Utc.with_ymd_and_hms(2027, 1, 5, 15, 0, 0).unwrap();
        assert_eq!(after_quiet(noon, 22, 7), noon);
    }
}
