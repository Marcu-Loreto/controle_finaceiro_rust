use casa_em_dia::{AppState, config::Config, integrations::asr, jobs};
use std::time::{Duration, Instant};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let cfg = Config::from_env()?;
    asr::check(&cfg)?;
    let st = AppState::connect(cfg).await?;
    tracing::info!(simulator = st.cfg.simulator, "worker iniciado");
    let mut last_periodic: Option<Instant> = None;
    loop {
        // Sinal de vida para o health check do contêiner.
        let _ = std::fs::write(std::env::temp_dir().join("casa-worker.alive"), b"ok");
        if last_periodic.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            if let Err(e) = jobs::periodic(&st).await {
                tracing::warn!("rotina periódica falhou: {e}");
            }
            last_periodic = Some(Instant::now());
        }
        let worked = match (
            jobs::process_next_event(&st).await,
            jobs::deliver_next(&st).await,
        ) {
            (Ok(a), Ok(b)) => a || b,
            _ => {
                tracing::warn!("falha no ciclo do worker; nova tentativa em instantes");
                tokio::time::sleep(Duration::from_secs(3)).await;
                false
            }
        };
        if !worked {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}
