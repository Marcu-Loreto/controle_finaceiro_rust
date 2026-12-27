//! Registros do ASR. Arquivo separado: o coletor de logs é global ao processo.
mod common;
mod fake_asr;
use casa_em_dia::integrations::asr::{self, settings::Mode};
use fake_asr::*;
use std::{
    io::Write,
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);
impl Write for Logs {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn logs_have_metrics_but_no_key_transcript_or_error_body() {
    let logs = Logs::default();
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let w = local_says();
    let (url, _) = ok().await;
    asr::transcribe(&config_with(Some(Mode::Hybrid), &url, &w), OGG)
        .await
        .unwrap();
    let (url, _) = fake(401, r#"{"error":"detalhe-secreto-da-conta"}"#, 0).await;
    asr::transcribe(&config_with(Some(Mode::Hybrid), &url, &w), OGG)
        .await
        .unwrap();
    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(
        text.contains("asr_completed") && text.contains("configuration_auth"),
        "{text}"
    );
    for secret in [KEY, "supermercado", "lanche", "detalhe-secreto", "Bearer"] {
        assert!(!text.contains(secret), "vazou: {secret}");
    }
}
