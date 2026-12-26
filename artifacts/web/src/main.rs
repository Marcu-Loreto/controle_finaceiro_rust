use casa_em_dia::{
    AppState, config::Config, error::AppError, household, integrations::evolution, web,
};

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
    // Recuperação para quem não tem administrador que ajude: casa-web reset-password-link email
    if let Some("reset-password-link") = std::env::args().nth(1).as_deref() {
        let email = std::env::args()
            .nth(2)
            .ok_or_else(|| anyhow::anyhow!("informe o e-mail da conta"))?;
        let st = AppState::connect(cfg).await?;
        let token = household::operator_password_reset(&st.db, &email)
            .await
            .map_err(|e| match e {
                AppError::NotFound => anyhow::anyhow!("nenhuma conta com este e-mail"),
                e => anyhow::anyhow!(e.message()),
            })?;
        println!(
            "Link de uso único, válido por 1 hora. Entregue somente à própria pessoa:\n{}/reset#{token}",
            st.cfg.app_base_url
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
