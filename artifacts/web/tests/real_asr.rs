//! Transcrição REAL (FFmpeg + whisper.cpp, modelo Base). Requer: bash scripts/setup-whisper.sh
//! A amostra é voz sintética (espeak-ng pt-BR); não substitui homologação com áudios humanos.
mod common;
use casa_em_dia::integrations::asr::{self, AsrError};

#[tokio::test]
#[ignore = "requer whisper.cpp e modelo"]
async fn real_whisper_transcribes_and_rejects_invalid() {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut cfg = common::config(String::new());
    cfg.whisper_bin = Some(format!("{root}/.local-data/bin/whisper-cli"));
    cfg.whisper_model = Some(format!("{root}/.local-data/models/ggml-base.bin"));
    let text = asr::transcribe(&cfg, include_bytes!("fixtures/gasto_ptbr.ogg"))
        .await
        .expect("transcrição");
    println!("transcrito: {text}");
    let lower = text.to_lowercase();
    assert!(
        lower.contains("cinquenta") || lower.contains("50"),
        "{text}"
    );
    assert_eq!(
        asr::transcribe(&cfg, b"nao sou audio mesmo").await,
        Err(AsrError::Invalid("Não reconheci o arquivo como áudio."))
    );
    assert!(matches!(
        asr::transcribe(&cfg, b"OggS-corrompido-corrompido").await,
        Err(AsrError::Invalid(_))
    ));
}

#[tokio::test]
#[ignore = "requer whisper.cpp, modelo e banco descartável"]
async fn real_whisper_through_simulator_upload() {
    let root = env!("CARGO_MANIFEST_DIR");
    let app = common::spawn_with(|c| {
        c.simulator = true;
        c.whisper_bin = Some(format!("{root}/.local-data/bin/whisper-cli"));
        c.whisper_model = Some(format!("{root}/.local-data/models/ggml-base.bin"));
    })
    .await;
    let p = common::owner(&app, "Ana").await;
    sqlx::query("INSERT INTO phone_links (id,household_id,user_id,phone,instance,verified_at) VALUES (gen_random_uuid(),$1,$2,'5511999990000','casa',now())")
        .bind(p.house).bind(p.id).execute(&app.st.db).await.unwrap();
    let url = format!("{}/dev/simulator/audio?phone=5511999990000", app.url);
    let audio = include_bytes!("fixtures/gasto_ptbr.ogg").to_vec();
    let blocked = p
        .web
        .http
        .post(&url)
        .body(audio.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 403, "sem token CSRF");
    let token = p.web.csrf().await;
    let sent = p
        .web
        .http
        .post(&url)
        .header("x-csrf-token", token)
        .body(audio)
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 204);
    while casa_em_dia::jobs::process_next_event(&app.st)
        .await
        .unwrap()
    {}
    let replies: Vec<String> = sqlx::query_scalar("SELECT body FROM outbox ORDER BY id")
        .fetch_all(&app.st.db)
        .await
        .unwrap();
    assert!(
        replies[0].starts_with("Transcrição do Whisper:") && replies.len() > 1,
        "{replies:?}"
    );
    assert_eq!(
        common::count(&app, "SELECT count(*) FROM transactions").await,
        0
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT count(*) FROM inbound_events WHERE media IS NOT NULL"
        )
        .await,
        0
    );
}
