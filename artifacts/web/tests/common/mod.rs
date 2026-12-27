//! Infraestrutura dos testes: banco descartável por teste, servidor HTTP real e navegador mínimo com cookies.
#![allow(dead_code)]
use casa_em_dia::{AppState, config::Config, web};
use sqlx::Connection;
use std::collections::HashMap;
use uuid::Uuid;

pub const SECRET: &str = "segredo-webhook-de-teste-123";

pub fn config(database_url: String) -> Config {
    Config {
        database_url,
        redis_url: std::env::var("TEST_REDIS_URL").ok(),
        port: 0,
        production: false,
        app_base_url: "https://casa.exemplo".into(),
        secret: "segredo-de-teste-com-mais-de-32-bytes".into(),
        run_migrations: true,
        cross_site_cookies: false,
        simulator: false,
        instance: "casa".into(),
        evolution_url: None,
        evolution_api_key: None,
        webhook_secret: Some(SECRET.into()),
        whisper_bin: None,
        whisper_model: None,
        asr_http_url: None,
        ffmpeg_bin: "ffmpeg".into(),
        asr_timeout_secs: 60,
        audio_max_bytes: 1024 * 1024,
        audio_max_secs: 30,
        static_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/static").into(),
        asr: Default::default(),
    }
}

pub struct App {
    pub st: AppState,
    pub url: String,
}

pub async fn spawn_with(change: impl FnOnce(&mut Config)) -> App {
    let admin =
        std::env::var("TEST_DATABASE_URL").expect("rode pelos testes com: bash scripts/test.sh");
    let name = format!("t_{}", Uuid::new_v4().simple());
    let mut conn = sqlx::PgConnection::connect(&admin).await.unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut conn)
        .await
        .unwrap();
    let url = format!("{}/{name}", admin.rsplit_once('/').unwrap().0);
    let mut cfg = config(url);
    change(&mut cfg);
    let st = AppState::connect(cfg).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = web::router(st.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    App { st, url }
}
pub async fn spawn() -> App {
    spawn_with(|_| {}).await
}

pub struct Browser {
    pub http: reqwest::Client,
    pub url: String,
}

pub struct Reply {
    pub status: u16,
    pub body: String,
    pub location: String,
}

impl Browser {
    pub fn new(app: &App) -> Self {
        let http = reqwest::Client::builder()
            .cookie_store(true)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        Browser {
            http,
            url: app.url.clone(),
        }
    }
    async fn reply(r: reqwest::Response) -> Reply {
        let status = r.status().as_u16();
        let location = r
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        Reply {
            status,
            location,
            body: r.text().await.unwrap(),
        }
    }
    pub async fn get(&self, path: &str) -> Reply {
        Self::reply(
            self.http
                .get(format!("{}{path}", self.url))
                .send()
                .await
                .unwrap(),
        )
        .await
    }
    pub async fn csrf(&self) -> String {
        let mut page = self.get("/households").await;
        if page.status != 200 {
            page = self.get("/login").await;
        }
        page.body
            .split("name=\"_csrf\" value=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string()
    }
    pub async fn post(&self, path: &str, form: &[(&str, &str)]) -> Reply {
        let token = self.csrf().await;
        let mut data: HashMap<&str, &str> = form.iter().copied().collect();
        data.insert("_csrf", &token);
        Self::reply(
            self.http
                .post(format!("{}{path}", self.url))
                .form(&data)
                .send()
                .await
                .unwrap(),
        )
        .await
    }
    /// POST que deve redirecionar (sucesso).
    pub async fn ok(&self, path: &str, form: &[(&str, &str)]) -> Reply {
        let r = self.post(path, form).await;
        assert_eq!(r.status, 303, "{path}: {}", r.body);
        r
    }
}

pub struct Person {
    pub web: Browser,
    pub id: Uuid,
    pub house: Uuid,
}

pub async fn register(app: &App, name: &str) -> (Browser, Uuid) {
    let web = Browser::new(app);
    let email = format!("{}@exemplo.test", name.to_lowercase());
    web.ok(
        "/register",
        &[
            ("name", name),
            ("email", &email),
            ("password", "senha-bem-longa-123"),
        ],
    )
    .await;
    let id = sqlx::query_scalar("SELECT id FROM users WHERE email=$1")
        .bind(email)
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    (web, id)
}

pub async fn owner(app: &App, name: &str) -> Person {
    let (web, id) = register(app, name).await;
    web.ok("/households", &[("name", &format!("Casa {name}"))])
        .await;
    let house = sqlx::query_scalar("SELECT household_id FROM members WHERE user_id=$1")
        .bind(id)
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    Person { web, id, house }
}

pub async fn category(app: &App, house: Uuid, name: &str) -> String {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM categories WHERE household_id=$1 AND name=$2")
        .bind(house)
        .bind(name)
        .fetch_one(&app.st.db)
        .await
        .unwrap()
        .to_string()
}
pub async fn wallet(app: &App, house: Uuid, name: &str) -> String {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM wallets WHERE household_id=$1 AND name LIKE $2")
        .bind(house)
        .bind(format!("{name}%"))
        .fetch_one(&app.st.db)
        .await
        .unwrap()
        .to_string()
}
pub async fn count(app: &App, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(&app.st.db).await.unwrap()
}
