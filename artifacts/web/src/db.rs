use crate::config::Config;
use sqlx::{PgPool, postgres::PgPoolOptions};

pub async fn connect(cfg: &Config) -> anyhow::Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .acquire_timeout(std::time::Duration::from_secs(15))
        .connect(&cfg.database_url)
        .await?;
    if cfg.run_migrations {
        sqlx::migrate!("./migrations").run(&pool).await?;
    }
    Ok(pool)
}
