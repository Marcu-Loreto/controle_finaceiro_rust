//! Configuração do reconhecimento de voz. Sem as variáveis novas, o comportamento é o da versão anterior.
use std::{sync::OnceLock, time::Duration};

pub const GROQ_URL: &str = "https://api.groq.com/openai/v1/audio/transcriptions";
pub const GROQ_MODELS: [&str; 2] = ["whisper-large-v3-turbo", "whisper-large-v3"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Local,
    Groq,
    Hybrid,
    Http,
}

#[derive(Clone)]
pub struct Secret(pub String);
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

#[derive(Clone, Debug)]
pub struct AsrSettings {
    /// `None` = ASR_MODE ausente: usa ASR_HTTP_URL, se houver, ou o Whisper local.
    pub mode: Option<Mode>,
    pub cloud_enabled: bool,
    pub groq_key: Option<Secret>,
    pub groq_model: String,
    /// Fixo em produção (não há variável de ambiente); os testes apontam para um servidor simulado.
    pub groq_url: String,
    pub groq_timeout: Duration,
    pub groq_connect_timeout: Duration,
    pub groq_max_retries: u32,
    pub fallback_enabled: bool,
    /// Tempo do Whisper local quando usado como reserva (padrão: ASR_TIMEOUT_SECS).
    pub fallback_timeout: Option<Duration>,
    /// Teto da transcrição inteira.
    pub total_timeout: Option<Duration>,
    pub language: String,
    pub whisper_threads: u32,
    pub show_transcript: bool,
    pub processing_notice: bool,
    pub log_metrics: bool,
    pub log_transcript: bool,
    /// Cliente HTTP reutilizado entre transcrições (criado no primeiro uso).
    pub client: OnceLock<reqwest::Client>,
}

impl Default for AsrSettings {
    fn default() -> Self {
        Self {
            mode: None,
            cloud_enabled: false,
            groq_key: None,
            groq_model: GROQ_MODELS[0].into(),
            groq_url: GROQ_URL.into(),
            groq_timeout: Duration::from_secs(10),
            groq_connect_timeout: Duration::from_secs(3),
            groq_max_retries: 0,
            fallback_enabled: true,
            fallback_timeout: None,
            total_timeout: None,
            language: "pt".into(),
            whisper_threads: 2,
            show_transcript: false,
            processing_notice: false,
            log_metrics: true,
            log_transcript: false,
            client: OnceLock::new(),
        }
    }
}

impl AsrSettings {
    /// `get` devolve a variável já sem valores vazios. Valores inválidos impedem a inicialização;
    /// as mensagens nunca repetem o valor recebido.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let d = Self::default();
        let flag = |name: &str, default: bool| -> anyhow::Result<bool> {
            match get(name).map(|v| v.trim().to_ascii_lowercase()).as_deref() {
                None => Ok(default),
                Some("true" | "1") => Ok(true),
                Some("false" | "0") => Ok(false),
                Some(_) => anyhow::bail!("{name} deve ser true ou false"),
            }
        };
        let number = |name: &str, min: u64, max: u64| -> anyhow::Result<Option<u64>> {
            get(name)
                .map(|v| {
                    v.trim()
                        .parse::<u64>()
                        .ok()
                        .filter(|n| (min..=max).contains(n))
                        .ok_or_else(|| {
                            anyhow::anyhow!("{name} deve ser um número de {min} a {max}")
                        })
                })
                .transpose()
        };
        let secs = |name: &str, max| {
            Ok::<_, anyhow::Error>(number(name, 1, max)?.map(Duration::from_secs))
        };
        let mode = match get("ASR_MODE")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            None => None,
            Some("local") => Some(Mode::Local),
            Some("groq") => Some(Mode::Groq),
            Some("hybrid") => Some(Mode::Hybrid),
            Some("http") => Some(Mode::Http),
            Some(_) => anyhow::bail!("ASR_MODE deve ser local, groq, hybrid ou http"),
        };
        let groq_model = get("GROQ_ASR_MODEL").unwrap_or(d.groq_model.clone());
        anyhow::ensure!(
            GROQ_MODELS.contains(&groq_model.as_str()),
            "GROQ_ASR_MODEL deve ser whisper-large-v3-turbo ou whisper-large-v3"
        );
        let language = get("ASR_LANGUAGE").unwrap_or(d.language.clone());
        anyhow::ensure!(
            language.len() == 2 && language.chars().all(|c| c.is_ascii_lowercase()),
            "ASR_LANGUAGE deve ter duas letras minúsculas (ex.: pt)"
        );
        let cloud = matches!(mode, Some(Mode::Groq | Mode::Hybrid));
        Ok(Self {
            mode,
            cloud_enabled: flag("ASR_CLOUD_ENABLED", false)?,
            groq_key: get("GROQ_API_KEY").map(|k| Secret(k.trim().to_string())),
            groq_model,
            groq_timeout: secs("GROQ_ASR_TIMEOUT_SECS", 120)?.unwrap_or(d.groq_timeout),
            groq_connect_timeout: secs("GROQ_ASR_CONNECT_TIMEOUT_SECS", 60)?
                .unwrap_or(d.groq_connect_timeout),
            groq_max_retries: number("GROQ_ASR_MAX_RETRIES", 0, 2)?.unwrap_or(0) as u32,
            fallback_enabled: flag("ASR_FALLBACK_ENABLED", true)?,
            fallback_timeout: secs("ASR_FALLBACK_TIMEOUT_SECS", 600)?,
            total_timeout: secs("ASR_TOTAL_TIMEOUT_SECS", 900)?
                .or(cloud.then(|| Duration::from_secs(135))),
            language,
            whisper_threads: number("WHISPER_THREADS", 1, 16)?
                .map_or(d.whisper_threads, |n| n as u32),
            show_transcript: flag("ASR_SHOW_TRANSCRIPT", false)?,
            processing_notice: flag("ASR_PROCESSING_NOTICE", false)?,
            log_metrics: flag("ASR_LOG_METRICS", true)?,
            log_transcript: flag("ASR_LOG_TRANSCRIPT", false)?,
            ..d
        })
    }
}
