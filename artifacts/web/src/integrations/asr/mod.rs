//! Reconhecimento de voz: Groq (opcional), whisper.cpp local ou servidor whisper.cpp via HTTP.
//! A responsabilidade termina no texto: nada aqui lê ou grava dados financeiros.
mod breaker;
mod groq;
mod ogg;
pub mod settings;

use crate::config::Config;
use settings::Mode;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::{process::Command, sync::Semaphore};

/// Uma conversão/inferência local por vez.
static SLOT: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));

#[derive(Debug, PartialEq)]
pub enum AsrError {
    /// Áudio recusado (mensagem para o usuário).
    Invalid(&'static str),
    /// Gravação sem fala.
    Silence,
    Unavailable,
    Failed,
}

#[derive(Clone, Copy, PartialEq)]
enum Engine {
    Local,
    Http,
}

fn local_ready(cfg: &Config) -> bool {
    cfg.whisper_bin.is_some()
        && cfg
            .whisper_model
            .as_deref()
            .is_some_and(|m| Path::new(m).is_file())
}

fn groq_ready(cfg: &Config) -> bool {
    matches!(cfg.asr.mode, Some(Mode::Groq | Mode::Hybrid))
        && cfg.asr.cloud_enabled
        && cfg.asr.groq_key.is_some()
}

/// Provedor que não sai do computador (ou da rede própria): o único, ou a reserva da Groq.
fn own_engine(cfg: &Config) -> Option<Engine> {
    let local = local_ready(cfg).then_some(Engine::Local);
    match cfg.asr.mode {
        None if cfg.asr_http_url.is_some() => Some(Engine::Http),
        None | Some(Mode::Local) => local,
        Some(Mode::Http) => cfg.asr_http_url.is_some().then_some(Engine::Http),
        Some(Mode::Groq) => None,
        Some(Mode::Hybrid) => local.filter(|_| cfg.asr.fallback_enabled || !groq_ready(cfg)),
    }
}

pub fn available(cfg: &Config) -> bool {
    groq_ready(cfg) || own_engine(cfg).is_some()
}

/// Verificação na partida do worker (o app web não transcreve e não precisa da chave).
pub fn check(cfg: &Config) -> anyhow::Result<()> {
    match cfg.asr.mode {
        Some(Mode::Groq) => {
            anyhow::ensure!(
                cfg.asr.cloud_enabled,
                "ASR_MODE=groq exige ASR_CLOUD_ENABLED=true"
            );
            anyhow::ensure!(
                cfg.asr.groq_key.is_some(),
                "ASR_MODE=groq exige GROQ_API_KEY"
            );
        }
        Some(Mode::Http) => {
            anyhow::ensure!(
                cfg.asr_http_url.is_some(),
                "ASR_MODE=http exige ASR_HTTP_URL"
            );
        }
        Some(Mode::Hybrid) if !groq_ready(cfg) => tracing::warn!(
            "ASR híbrido sem ASR_CLOUD_ENABLED=true ou GROQ_API_KEY: usando somente o Whisper local"
        ),
        _ => {}
    }
    Ok(())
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

/// Dados sem conteúdo, para o registro de cada transcrição.
#[derive(Default)]
struct Metrics {
    provider: &'static str,
    model: String,
    audio_ms: Option<u64>,
    convert_ms: u64,
    inference_ms: u64,
    attempts: u32,
    fallback: Option<&'static str>,
    http_status: Option<u16>,
}

/// Arquivos temporários; o diretório é removido ao sair do escopo, inclusive em erro ou timeout.
struct Wav {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

async fn to_wav(cfg: &Config, audio: &[u8], m: &mut Metrics) -> Result<Wav, AsrError> {
    let started = Instant::now();
    let _slot = SLOT.acquire().await.map_err(|_| AsrError::Failed)?;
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
    let bytes = tokio::fs::read(&wav).await.map_err(|_| AsrError::Failed)?;
    // O FFmpeg pode gravar outros blocos antes do áudio: procurar o bloco "data".
    let pcm = bytes
        .windows(4)
        .position(|w| w == b"data")
        .and_then(|i| bytes.get(i + 8..))
        .ok_or(AsrError::Failed)?;
    if pcm.len() as u64 / 32_000 > u64::from(cfg.audio_max_secs) {
        return Err(AsrError::Invalid("O áudio é longo demais."));
    }
    m.audio_ms.get_or_insert(pcm.len() as u64 / 32);
    m.convert_ms = started.elapsed().as_millis() as u64;
    // Silêncio confirmado: nenhuma amostra acima de ~-48 dBFS. Não vale a pena rodar o modelo.
    let detect = matches!(cfg.asr.mode, Some(Mode::Groq | Mode::Hybrid));
    if detect
        && pcm
            .chunks_exact(2)
            .all(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() < 128)
    {
        return Err(AsrError::Silence);
    }
    Ok(Wav {
        _dir: dir,
        path: wav,
    })
}

/// Normaliza espaços e limita o tamanho; marcações como `[BLANK_AUDIO]` contam como vazio.
fn clean(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let marker = (text.starts_with('[') && text.ends_with(']'))
        || (text.starts_with('(') && text.ends_with(')'));
    if marker {
        return String::new();
    }
    text.chars().take(1000).collect()
}

async fn own_transcribe(
    cfg: &Config,
    engine: Engine,
    wav: &Wav,
    limit: Duration,
) -> Result<String, AsrError> {
    let _slot = SLOT.acquire().await.map_err(|_| AsrError::Failed)?;
    let text = if engine == Engine::Http {
        // Contrato do whisper-server (whisper.cpp): POST multipart /inference → {"text": "..."}.
        let url = cfg.asr_http_url.as_deref().ok_or(AsrError::Unavailable)?;
        let part = reqwest::multipart::Part::bytes(
            tokio::fs::read(&wav.path)
                .await
                .map_err(|_| AsrError::Failed)?,
        )
        .file_name("audio.wav");
        let form = reqwest::multipart::Form::new()
            .part("file", part)
            .text("language", cfg.asr.language.clone())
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
            .args(["-l", &cfg.asr.language, "-nt", "-np", "-t"])
            .arg(cfg.asr.whisper_threads.to_string())
            .arg("-f")
            .arg(&wav.path);
        let out = run(w, limit).await?;
        if !out.status.success() {
            return Err(AsrError::Failed);
        }
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    Ok(clean(&text))
}

/// Groq com no máximo `1 + GROQ_ASR_MAX_RETRIES` tentativas, respeitando o teto total.
async fn cloud(
    cfg: &Config,
    audio: &[u8],
    name: &'static str,
    deadline: Option<Instant>,
    m: &mut Metrics,
) -> Result<String, groq::Failure> {
    use groq::Failure;
    let s = &cfg.asr;
    let key = s.groq_key.as_ref().ok_or(Failure::Auth(401))?;
    loop {
        let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        let limit = left.map_or(s.groq_timeout, |l| l.min(s.groq_timeout));
        m.attempts += 1;
        let result = groq::request(s, key, audio.to_vec(), name, limit)
            .await
            .and_then(|t| {
                Some(clean(&t))
                    .filter(|t| !t.is_empty())
                    .ok_or(Failure::Empty)
            });
        match result {
            Ok(text) => {
                breaker::success(&s.groq_url);
                return Ok(text);
            }
            Err(f) => {
                m.http_status = f.status();
                let wait = match f {
                    Failure::Timeout | Failure::Connect | Failure::Server(_) => {
                        Some(Duration::from_millis(200))
                    }
                    Failure::RateLimited(Some(after)) if after <= Duration::from_secs(2) => {
                        Some(after)
                    }
                    _ => None,
                };
                match wait {
                    Some(w) if m.attempts <= s.groq_max_retries => tokio::time::sleep(w).await,
                    _ => {
                        breaker::failure(&s.groq_url, f);
                        return Err(f);
                    }
                }
            }
        }
    }
}

async fn route(
    cfg: &Config,
    audio: &[u8],
    deadline: Option<Instant>,
    m: &mut Metrics,
) -> Result<String, AsrError> {
    let own = own_engine(cfg);
    // OGG/Opus íntegro vai direto para a Groq; o restante é validado e convertido pelo FFmpeg.
    let opus = ogg::opus_millis(audio);
    let mut wav = None;
    let started = Instant::now();
    if groq_ready(cfg) {
        if let Some(ms) = opus {
            if ms > u64::from(cfg.audio_max_secs) * 1000 + 999 {
                return Err(AsrError::Invalid("O áudio é longo demais."));
            }
            m.audio_ms = Some(ms);
        } else {
            wav = Some(to_wav(cfg, audio, m).await?);
        }
        let failure = if breaker::open(&cfg.asr.groq_url) {
            "cooldown"
        } else {
            let (bytes, name) = match &wav {
                Some(w) => (
                    tokio::fs::read(&w.path)
                        .await
                        .map_err(|_| AsrError::Failed)?,
                    "audio.wav",
                ),
                None => (audio.to_vec(), "audio.ogg"),
            };
            m.provider = "groq";
            m.model = cfg.asr.groq_model.clone();
            match cloud(cfg, &bytes, name, deadline, m).await {
                Ok(text) => {
                    m.inference_ms = started.elapsed().as_millis() as u64;
                    return Ok(text);
                }
                Err(f) => {
                    if let groq::Failure::Auth(status) = f {
                        tracing::warn!(status, "Groq recusou a credencial; confira GROQ_API_KEY");
                    }
                    f.reason()
                }
            }
        };
        m.fallback = Some(failure);
        if own.is_none() {
            // Sem reserva, transcrição vazia de áudio válido é tratada como gravação sem fala.
            return Err(if failure == "empty_transcript" {
                AsrError::Silence
            } else {
                AsrError::Unavailable
            });
        }
    }
    let Some(engine) = own else {
        return Err(AsrError::Unavailable);
    };
    let used_fallback = m.fallback.is_some();
    let wav = match wav {
        Some(w) => w,
        None => to_wav(cfg, audio, m).await?,
    };
    m.provider = if engine == Engine::Http {
        "http"
    } else {
        "local"
    };
    m.model = match engine {
        Engine::Http => String::new(),
        Engine::Local => cfg
            .whisper_model
            .as_deref()
            .and_then(|p| Path::new(p).file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    let step = cfg
        .asr
        .fallback_timeout
        .filter(|_| used_fallback)
        .unwrap_or(Duration::from_secs(cfg.asr_timeout_secs));
    let started = Instant::now();
    let text = own_transcribe(cfg, engine, &wav, step).await;
    m.inference_ms = started.elapsed().as_millis() as u64;
    match text {
        Ok(t) if t.is_empty() => Err(AsrError::Silence),
        other => other,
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
    let started = Instant::now();
    let mut m = Metrics::default();
    let deadline = cfg.asr.total_timeout.map(|t| started + t);
    let result = match deadline {
        // Estourar o teto cancela a tarefa: processos filhos são encerrados e os temporários apagados.
        Some(d) => tokio::time::timeout_at(d.into(), route(cfg, audio, deadline, &mut m))
            .await
            .unwrap_or(Err(AsrError::Failed)),
        None => route(cfg, audio, None, &mut m).await,
    };
    if cfg.asr.log_metrics {
        let status = match &result {
            Ok(_) => "success",
            Err(AsrError::Invalid(_)) => "invalid_audio",
            Err(AsrError::Silence) => "silence",
            Err(AsrError::Unavailable) => "unavailable",
            Err(AsrError::Failed) => "failed",
        };
        tracing::info!(
            provider = m.provider,
            model = %m.model,
            status,
            audio_duration_ms = m.audio_ms,
            audio_bytes = audio.len(),
            convert_ms = m.convert_ms,
            asr_latency_ms = m.inference_ms,
            total_ms = started.elapsed().as_millis() as u64,
            fallback_used = m.fallback.is_some(),
            fallback_reason = m.fallback,
            http_status = m.http_status,
            groq_attempts = m.attempts,
            "asr_completed"
        );
    }
    // Conteúdo falado só em desenvolvimento, mesmo se a variável for ligada.
    if cfg.asr.log_transcript && !cfg.production {
        if let Ok(t) = &result {
            tracing::debug!(transcript = %t, "asr_transcript");
        }
    }
    result
}
