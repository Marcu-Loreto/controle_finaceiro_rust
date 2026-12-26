//! Transcrição local: FFmpeg + whisper.cpp (binário sem shell) ou servidor whisper.cpp via HTTP.
use crate::config::Config;
use std::{path::Path, sync::LazyLock, time::Duration};
use tokio::{process::Command, sync::Semaphore};

static SLOT: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));

#[derive(Debug, PartialEq)]
pub enum AsrError {
    /// Áudio recusado (mensagem para o usuário).
    Invalid(&'static str),
    Unavailable,
    Failed,
}

pub fn available(cfg: &Config) -> bool {
    cfg.asr_http_url.is_some()
        || (cfg.whisper_bin.is_some()
            && cfg
                .whisper_model
                .as_deref()
                .is_some_and(|m| Path::new(m).is_file()))
}

fn looks_like_audio(b: &[u8]) -> bool {
    b.len() > 12
        && (b.starts_with(b"OggS")
            || b.starts_with(b"ID3")
            || (b[0] == 0xFF && b[1] & 0xE0 == 0xE0)
            || (b.starts_with(b"RIFF") && &b[8..12] == b"WAVE")
            || &b[4..8] == b"ftyp")
}

async fn run(mut cmd: Command, limit: Duration) -> Result<std::process::Output, AsrError> {
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    match tokio::time::timeout(limit, cmd.output()).await {
        Ok(Ok(o)) => Ok(o),
        Ok(Err(_)) => Err(AsrError::Unavailable),
        Err(_) => Err(AsrError::Failed),
    }
}

pub async fn transcribe(cfg: &Config, audio: &[u8]) -> Result<String, AsrError> {
    if audio.len() > cfg.audio_max_bytes {
        return Err(AsrError::Invalid("O áudio é grande demais."));
    }
    if !looks_like_audio(audio) {
        return Err(AsrError::Invalid("Não reconheci o arquivo como áudio."));
    }
    if !available(cfg) {
        return Err(AsrError::Unavailable);
    }
    let _slot = SLOT.acquire().await.map_err(|_| AsrError::Failed)?;
    // O diretório é removido ao sair do escopo, inclusive em erro ou timeout.
    let dir = tempfile::Builder::new()
        .prefix("casa-asr-")
        .tempdir()
        .map_err(|_| AsrError::Failed)?;
    let (input, wav) = (dir.path().join("in.bin"), dir.path().join("out.wav"));
    tokio::fs::write(&input, audio)
        .await
        .map_err(|_| AsrError::Failed)?;
    let limit = Duration::from_secs(cfg.asr_timeout_secs);
    let mut ff = Command::new(&cfg.ffmpeg_bin);
    ff.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ])
    .arg(&input)
    .args(["-vn", "-t"])
    .arg((cfg.audio_max_secs + 1).to_string())
    .args(["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-f", "wav"])
    .arg(&wav);
    if !run(ff, limit).await?.status.success() {
        return Err(AsrError::Invalid(
            "O áudio está corrompido ou em formato não suportado.",
        ));
    }
    let size = tokio::fs::metadata(&wav)
        .await
        .map_err(|_| AsrError::Failed)?
        .len();
    if size / 32_000 > u64::from(cfg.audio_max_secs) {
        return Err(AsrError::Invalid("O áudio é longo demais."));
    }
    let text = if let Some(url) = &cfg.asr_http_url {
        // Contrato do whisper-server (whisper.cpp): POST multipart /inference → {"text": "..."}.
        let part = reqwest::multipart::Part::bytes(
            tokio::fs::read(&wav).await.map_err(|_| AsrError::Failed)?,
        )
        .file_name("audio.wav");
        let form = reqwest::multipart::Form::new()
            .part("file", part)
            .text("language", "pt")
            .text("response_format", "json");
        let client = reqwest::Client::builder()
            .timeout(limit)
            .build()
            .map_err(|_| AsrError::Failed)?;
        let res = client
            .post(url)
            .multipart(form)
            .send()
            .await
            .map_err(|_| AsrError::Unavailable)?;
        let body: serde_json::Value = res
            .error_for_status()
            .map_err(|_| AsrError::Failed)?
            .json()
            .await
            .map_err(|_| AsrError::Failed)?;
        body.get("text")
            .and_then(|t| t.as_str())
            .ok_or(AsrError::Failed)?
            .to_string()
    } else {
        let mut w = Command::new(cfg.whisper_bin.as_deref().ok_or(AsrError::Unavailable)?);
        w.arg("-m")
            .arg(cfg.whisper_model.as_deref().ok_or(AsrError::Unavailable)?)
            .args(["-l", "pt", "-nt", "-np", "-t", "2", "-f"])
            .arg(&wav);
        let out = run(w, limit).await?;
        if !out.status.success() {
            return Err(AsrError::Failed);
        }
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(AsrError::Failed);
    }
    Ok(text.chars().take(1000).collect())
}
