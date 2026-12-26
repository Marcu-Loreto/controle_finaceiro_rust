use crate::config::Config;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub cfg: Arc<Config>,
    pub redis: Option<redis::aio::ConnectionManager>,
}

impl AppState {
    pub async fn connect(cfg: Config) -> anyhow::Result<Self> {
        let db = crate::db::connect(&cfg).await?;
        let redis = match &cfg.redis_url {
            Some(url) => {
                let client = redis::Client::open(url.as_str())?;
                match tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    client.get_connection_manager(),
                )
                .await
                {
                    Ok(Ok(c)) => Some(c),
                    _ => {
                        tracing::warn!(
                            "Redis indisponível; contexto de conversa usará somente o PostgreSQL"
                        );
                        None
                    }
                }
            }
            None => None,
        };
        Ok(Self {
            db,
            cfg: Arc::new(cfg),
            redis,
        })
    }
}
