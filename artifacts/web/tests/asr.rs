//! ASR híbrido: provedores e roteamento contra uma Groq simulada e um whisper-cli falso.
//! FFmpeg é o real. Nenhuma chamada sai da máquina.
mod common;
mod fake_asr;
use axum::{Router, routing::post};
use casa_em_dia::{
    integrations::asr::{
        self, AsrError,
        settings::{AsrSettings, Mode, Secret},
    },
    jobs,
};
use common::*;
use fake_asr::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

#[tokio::test]
async fn groq_gets_the_original_ogg_and_only_the_model_parameters() {
    let (url, seen) = ok().await;
    let w = local_says();
    let mut cfg = config_with(Some(Mode::Hybrid), &url, &w);
    // Se o FFmpeg fosse usado neste caminho, a transcrição falharia.
    cfg.ffmpeg_bin = "/nao/existe".into();
    assert_eq!(asr::transcribe(&cfg, OGG).await.as_deref(), Ok(SAID));
    cfg.asr.groq_model = "whisper-large-v3".into();
    assert!(asr::transcribe(&cfg, OGG).await.is_ok());
    let s = seen.lock().unwrap();
    let mut names: Vec<&str> = s.calls[0].keys().map(String::as_str).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "file_len",
            "file_name",
            "language",
            "model",
            "response_format",
            "temperature"
        ]
    );
    assert_eq!(s.calls[0]["file_name"], "audio.ogg");
    assert_eq!(s.calls[0]["file_len"], OGG.len().to_string());
    assert_eq!(s.calls[0]["model"], "whisper-large-v3-turbo");
    assert_eq!(s.calls[0]["language"], "pt");
    assert_eq!(s.calls[1]["model"], "whisper-large-v3");
    assert_eq!(s.auth[0], format!("Bearer {KEY}"));
    assert!(w.runs().is_empty());
}

#[tokio::test]
async fn every_eligible_failure_falls_back_in_hybrid_and_not_in_groq_mode() {
    for (status, body) in [
        (400, "{}"),
        (401, "{}"),
        (403, "{}"),
        (429, "{}"),
        (500, "erro"),
        (503, "erro"),
        (200, "isto não é json"),
        (200, r#"{"sem":"texto"}"#),
        (200, r#"{"text":"   "}"#),
    ] {
        let (url, seen) = fake(status, body, 0).await;
        let w = local_says();
        let cfg = config_with(Some(Mode::Hybrid), &url, &w);
        assert_eq!(
            asr::transcribe(&cfg, OGG).await.as_deref(),
            Ok("gastei vinte reais de lanche no pix"),
            "{status} {body}"
        );
        assert_eq!(
            (seen.lock().unwrap().calls.len(), w.runs().len()),
            (1, 1),
            "{status}"
        );

        let (url, _) = fake(status, body, 0).await;
        let w = local_says();
        let cfg = config_with(Some(Mode::Groq), &url, &w);
        let expected = if body.contains(r#""   ""#) {
            AsrError::Silence
        } else {
            AsrError::Unavailable
        };
        assert_eq!(
            asr::transcribe(&cfg, OGG).await,
            Err(expected),
            "{status} {body}"
        );
        assert!(w.runs().is_empty(), "modo groq não executa o Whisper local");
    }
}

#[tokio::test]
async fn timeout_and_connection_errors_fall_back() {
    let (slow, _) = fake(200, r#"{"text":"tarde"}"#, 5_000).await;
    for url in [slow.as_str(), "http://127.0.0.1:1/transcriptions"] {
        let w = local_says();
        let mut cfg = config_with(Some(Mode::Hybrid), url, &w);
        cfg.asr.groq_timeout = Duration::from_millis(300);
        assert!(
            asr::transcribe(&cfg, OGG).await.unwrap().contains("lanche"),
            "{url}"
        );
        assert_eq!(w.runs().len(), 1);
    }
}

#[tokio::test]
async fn local_legacy_and_disabled_cloud_never_call_groq() {
    let (url, seen) = ok().await;
    let w = local_says();
    for mode in [Some(Mode::Local), None] {
        assert!(
            asr::transcribe(&config_with(mode, &url, &w), OGG)
                .await
                .unwrap()
                .contains("lanche")
        );
    }
    for mode in [Mode::Hybrid, Mode::Groq] {
        let mut cfg = config_with(Some(mode), &url, &w);
        cfg.asr.cloud_enabled = false;
        let got = asr::transcribe(&cfg, OGG).await;
        assert_eq!(got.is_ok(), mode == Mode::Hybrid);
        assert_eq!(asr::check(&cfg).is_ok(), mode == Mode::Hybrid);
    }
    // Sem chave, o local funciona normalmente.
    let mut cfg = config_with(Some(Mode::Local), &url, &w);
    cfg.asr.groq_key = None;
    assert!(asr::transcribe(&cfg, OGG).await.is_ok());
    assert!(seen.lock().unwrap().calls.is_empty());
    assert!(
        w.runs()
            .iter()
            .all(|r| r.contains("-l pt") && r.contains("-t 2")),
        "{:?}",
        w.runs()
    );
}

#[tokio::test]
async fn http_server_mode_and_legacy_precedence_are_kept() {
    let (groq, seen) = ok().await;
    let (server, http_seen) = {
        let handler = || async { axum::Json(json!({"text": "saldo"})) };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/inference", listener.local_addr().unwrap());
        let count = Arc::new(Mutex::new(0));
        let c = count.clone();
        let app = Router::new().route(
            "/inference",
            post(move || {
                *c.lock().unwrap() += 1;
                handler()
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, count)
    };
    let w = local_says();
    for mode in [None, Some(Mode::Http)] {
        let mut cfg = config_with(mode, &groq, &w);
        cfg.asr_http_url = Some(server.clone());
        assert_eq!(asr::transcribe(&cfg, OGG).await.as_deref(), Ok("saldo"));
    }
    assert_eq!(*http_seen.lock().unwrap(), 2);
    assert!(w.runs().is_empty() && seen.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn invalid_long_or_silent_audio_is_not_sent_or_retried() {
    let (url, seen) = ok().await;
    let w = local_says();
    let mut cfg = config_with(Some(Mode::Hybrid), &url, &w);
    for bad in [&b"nao sou audio mesmo"[..], b"OggS-corrompido-corrompido"] {
        assert!(matches!(
            asr::transcribe(&cfg, bad).await,
            Err(AsrError::Invalid(_))
        ));
    }
    cfg.audio_max_secs = 2;
    assert_eq!(
        asr::transcribe(&cfg, OGG).await,
        Err(AsrError::Invalid("O áudio é longo demais."))
    );
    cfg.audio_max_secs = 30;
    cfg.audio_max_bytes = 100;
    assert_eq!(
        asr::transcribe(&cfg, OGG).await,
        Err(AsrError::Invalid("O áudio é grande demais."))
    );
    assert!(seen.lock().unwrap().calls.is_empty() && w.runs().is_empty());

    // Um segundo de silêncio em WAV: nem a Groq nem o modelo local rodam.
    cfg.audio_max_bytes = 1024 * 1024;
    let mut wav = b"RIFF".to_vec();
    wav.extend(32036u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for v in [16u32, 0x0001_0001, 16000, 32000, 0x0010_0002] {
        wav.extend(v.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend(32000u32.to_le_bytes());
    wav.extend(vec![0u8; 32000]);
    assert_eq!(asr::transcribe(&cfg, &wav).await, Err(AsrError::Silence));
    assert!(seen.lock().unwrap().calls.is_empty() && w.runs().is_empty());
}

#[tokio::test]
async fn total_timeout_retries_and_cooldown_are_bounded() {
    // Teto total menor que os tempos de cada etapa.
    let (url, _) = fake(200, r#"{"text":"tarde"}"#, 5_000).await;
    let w = Whisper::new("sleep 5");
    let mut cfg = config_with(Some(Mode::Hybrid), &url, &w);
    cfg.asr.total_timeout = Some(Duration::from_millis(1500));
    cfg.asr.groq_timeout = Duration::from_millis(700);
    let started = std::time::Instant::now();
    assert_eq!(asr::transcribe(&cfg, OGG).await, Err(AsrError::Failed));
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );

    let (url, seen) = fake(500, "x", 0).await;
    let w = local_says();
    let mut cfg = config_with(Some(Mode::Hybrid), &url, &w);
    cfg.asr.groq_max_retries = 2;
    assert!(asr::transcribe(&cfg, OGG).await.is_ok());
    assert_eq!(seen.lock().unwrap().calls.len(), 3, "1 tentativa + 2");

    // Três falhas seguidas pausam a Groq; um 429 pausa na hora.
    for (status, expected) in [(500, 3), (429, 1)] {
        let (url, seen) = fake(status, "x", 0).await;
        let cfg = config_with(Some(Mode::Hybrid), &url, &w);
        for _ in 0..5 {
            assert!(asr::transcribe(&cfg, OGG).await.is_ok());
        }
        assert_eq!(seen.lock().unwrap().calls.len(), expected, "{status}");
    }
}

#[test]
fn configuration_is_validated_and_defaults_keep_old_behaviour() {
    let load = |pairs: &[(&str, &str)]| {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        AsrSettings::from_lookup(|k| map.get(k).cloned())
    };
    let d = load(&[]).unwrap();
    assert!(
        d.mode.is_none() && !d.cloud_enabled && !d.show_transcript && d.total_timeout.is_none()
    );
    assert_eq!(d.whisper_threads, 2);
    let h = load(&[
        ("ASR_MODE", "hybrid"),
        ("GROQ_API_KEY", KEY),
        ("WHISPER_THREADS", "1"),
    ])
    .unwrap();
    assert_eq!((h.cloud_enabled, h.whisper_threads), (false, 1));
    assert_eq!(h.total_timeout, Some(Duration::from_secs(135)));
    assert!(
        !format!("{h:?}").contains(KEY),
        "a chave não aparece na depuração"
    );
    for bad in [
        ("ASR_MODE", "nuvem"),
        ("ASR_CLOUD_ENABLED", "sim"),
        ("GROQ_ASR_MODEL", "outro"),
        ("GROQ_ASR_TIMEOUT_SECS", "0"),
        ("GROQ_ASR_MAX_RETRIES", "9"),
        ("ASR_LANGUAGE", "pt; rm"),
        ("WHISPER_THREADS", "x"),
    ] {
        let error = load(&[bad]).unwrap_err().to_string();
        assert!(error.contains(bad.0) && !error.contains("rm"), "{error}");
    }
}

// --- Fluxo completo pelo webhook (banco descartável) -------------------------------------------

async fn evolution() -> (String, Arc<Mutex<Vec<String>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    let media = || async {
        use base64::Engine;
        axum::Json(json!({"base64": base64::engine::general_purpose::STANDARD.encode(OGG)}))
    };
    let send = move |axum::Json(v): axum::Json<Value>| {
        let log = log.clone();
        async move {
            log.lock()
                .unwrap()
                .push(v["text"].as_str().unwrap().to_string());
            axum::Json(json!({}))
        }
    };
    let app = Router::new()
        .route("/chat/getBase64FromMediaMessage/casa", post(media))
        .route("/message/sendText/casa", post(send));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, sent)
}

async fn audio_from(app: &App, phone: &str, id: &str) {
    let body = json!({"event": "messages.upsert", "instance": "casa", "data": {
        "key": {"remoteJid": format!("{phone}@s.whatsapp.net"), "fromMe": false, "id": id},
        "message": {"audioMessage": {"seconds": 4}}}});
    let r = reqwest::Client::new()
        .post(format!("{}/webhooks/evolution", app.url))
        .header("x-webhook-secret", SECRET)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    while jobs::process_next_event(&app.st).await.unwrap() {}
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn whatsapp_audio_shows_transcript_and_never_duplicates_money() {
    let (groq, seen) = ok().await;
    let (evo, sent) = evolution().await;
    let app = spawn_with(|c| {
        c.evolution_url = Some(evo.clone());
        c.evolution_api_key = Some("chave-falsa".into());
        c.asr = AsrSettings {
            mode: Some(Mode::Hybrid),
            cloud_enabled: true,
            groq_key: Some(Secret(KEY.into())),
            groq_url: groq.clone(),
            show_transcript: true,
            processing_notice: true,
            ..Default::default()
        };
    })
    .await;
    let p = owner(&app, "Eli").await;
    sqlx::query("INSERT INTO phone_links (id,household_id,user_id,phone,instance,verified_at) VALUES (gen_random_uuid(),$1,$2,'5511999990000','casa',now())")
        .bind(p.house).bind(p.id).execute(&app.st.db).await.unwrap();

    audio_from(&app, "5511000000000", "desconhecido").await;
    assert!(
        seen.lock().unwrap().calls.is_empty(),
        "não vinculado não aciona a Groq"
    );

    audio_from(&app, "5511999990000", "a1").await;
    audio_from(&app, "5511999990000", "a1").await; // repetição do webhook
    assert_eq!(seen.lock().unwrap().calls.len(), 1);
    assert_eq!(sent.lock().unwrap().len(), 1, "um aviso por mensagem");
    let replies: Vec<String> =
        sqlx::query_scalar("SELECT body FROM outbox WHERE body<>'' ORDER BY id")
            .fetch_all(&app.st.db)
            .await
            .unwrap();
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert!(
        replies[0].starts_with(&format!("Entendi seu áudio como:\n“{SAID}”")),
        "{}",
        replies[0]
    );
    assert!(replies[0].contains("R$ 150,00"));
    assert_eq!(
        count(&app, "SELECT count(*) FROM transactions").await,
        0,
        "só com confirmação"
    );

    for (i, id) in ["c1", "c1"].iter().enumerate() {
        let body = json!({"event": "messages.upsert", "instance": "casa", "data": {
            "key": {"remoteJid": "5511999990000@s.whatsapp.net", "fromMe": false, "id": id},
            "message": {"conversation": "1"}}});
        reqwest::Client::new()
            .post(format!("{}/webhooks/evolution", app.url))
            .header("x-webhook-secret", SECRET)
            .json(&body)
            .send()
            .await
            .unwrap();
        while jobs::process_next_event(&app.st).await.unwrap() {}
        assert_eq!(
            count(&app, "SELECT count(*) FROM transactions").await,
            1,
            "{i}"
        );
    }
}
