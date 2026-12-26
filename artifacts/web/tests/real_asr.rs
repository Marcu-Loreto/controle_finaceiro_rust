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
