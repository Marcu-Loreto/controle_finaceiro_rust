use crate::integrations::asr::settings::AsrSettings;
use std::env;

#[derive(Clone, Debug)]
pub struct Config {
    pub database_url: String,
    pub redis_url: Option<String>,
    pub port: u16,
    pub production: bool,
    pub app_base_url: String,
    pub secret: String,
    pub run_migrations: bool,
    /// Cookies SameSite=None (necessário quando a aplicação roda dentro do iframe da prévia).
    pub cross_site_cookies: bool,
    pub simulator: bool,
    pub instance: String,
    pub evolution_url: Option<String>,
    pub evolution_api_key: Option<String>,
    pub webhook_secret: Option<String>,
    pub whisper_bin: Option<String>,
    pub whisper_model: Option<String>,
    pub asr_http_url: Option<String>,
    pub ffmpeg_bin: String,
    pub asr_timeout_secs: u64,
    pub audio_max_bytes: usize,
    pub audio_max_secs: u32,
    pub static_dir: String,
    pub asr: AsrSettings,
}

fn opt(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}
fn flag(name: &str, default: bool) -> bool {
    opt(name)
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(default)
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let production = opt("APP_ENV").as_deref() == Some("production");
        let secret =
            opt("SESSION_SECRET").ok_or_else(|| anyhow::anyhow!("SESSION_SECRET é obrigatório"))?;
        anyhow::ensure!(
            secret.len() >= 16,
            "SESSION_SECRET precisa de ao menos 16 caracteres"
        );
        let simulator = flag("SIMULATOR", false);
        anyhow::ensure!(
            !(production && simulator),
            "SIMULATOR não pode ser habilitado em produção"
        );
        let replit_dev = opt("REPLIT_DEV_DOMAIN");
        let app_base_url = opt("APP_BASE_URL")
            .or_else(|| {
                replit_dev
                    .as_ref()
                    .filter(|_| !production)
                    .map(|d| format!("https://{d}"))
            })
            .unwrap_or_else(|| "http://localhost:8080".into());
        let url = url::Url::parse(&app_base_url)?;
        anyhow::ensure!(
            matches!(url.scheme(), "http" | "https"),
            "APP_BASE_URL inválida"
        );
        Ok(Self {
            database_url: opt("DATABASE_URL")
                .ok_or_else(|| anyhow::anyhow!("DATABASE_URL é obrigatório"))?,
            redis_url: opt("REDIS_URL"),
            port: opt("PORT").and_then(|p| p.parse().ok()).unwrap_or(8080),
            production,
            app_base_url: app_base_url.trim_end_matches('/').to_string(),
            secret,
            run_migrations: flag("RUN_MIGRATIONS", !production),
            cross_site_cookies: flag("COOKIE_CROSS_SITE", !production && replit_dev.is_some()),
            simulator,
            instance: opt("EVOLUTION_INSTANCE").unwrap_or_else(|| "casa".into()),
            evolution_url: opt("EVOLUTION_URL"),
            evolution_api_key: opt("EVOLUTION_API_KEY"),
            webhook_secret: opt("WEBHOOK_SECRET").filter(|s| s.len() >= 16),
            whisper_bin: opt("WHISPER_BIN"),
            whisper_model: opt("WHISPER_MODEL"),
            asr_http_url: opt("ASR_HTTP_URL"),
            ffmpeg_bin: opt("FFMPEG_BIN").unwrap_or_else(|| "ffmpeg".into()),
            asr_timeout_secs: opt("ASR_TIMEOUT_SECS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(90),
            audio_max_bytes: opt("AUDIO_MAX_BYTES")
                .and_then(|v| v.parse().ok())
                .unwrap_or(5 * 1024 * 1024),
            audio_max_secs: opt("AUDIO_MAX_SECS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(120),
            static_dir: opt("STATIC_DIR").unwrap_or_else(|| "static".into()),
            asr: AsrSettings::from_lookup(opt)?,
        })
    }
}
