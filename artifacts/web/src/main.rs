use casa_em_dia::{AppState, config::Config, integrations::evolution, web};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let cfg = Config::from_env()?;
    // Comando administrativo: casa-web set-webhook http://app:8080/webhooks/evolution
    if let Some("set-webhook") = std::env::args().nth(1).as_deref() {
        let url = std::env::args()
            .nth(2)
            .ok_or_else(|| anyhow::anyhow!("informe a URL do webhook"))?;
        let client = evolution::Client::from_config(&cfg)
            .ok_or_else(|| anyhow::anyhow!("defina EVOLUTION_URL e EVOLUTION_API_KEY"))?;
        let secret = cfg
            .webhook_secret
            .ok_or_else(|| anyhow::anyhow!("defina WEBHOOK_SECRET (16+ caracteres)"))?;
        client.set_webhook(&url, &secret).await?;
        println!(
            "Webhook configurado (Evolution API {}).",
            evolution::VERSION
        );
        return Ok(());
    }
    let st = AppState::connect(cfg).await?;
    let port = st.cfg.port;
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!(port, "Casa em Dia no ar");
    axum::serve(listener, web::router(st)).await?;
    Ok(())
}
