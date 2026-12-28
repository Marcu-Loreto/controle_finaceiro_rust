mod auth;
mod dashboard;
mod hooks;
mod planning;
mod reports;
mod settings;
mod transactions;

use crate::{
    AppState,
    error::{AppError, Result},
    household::{random_token, sha},
    ledger::Actor,
};
use askama::Template;
use axum::extract::MatchedPath;
use axum::{
    Extension, Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, FromRequestParts, Request, State},
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use hmac::{Hmac, Mac};
use std::collections::HashMap;
use tower_http::services::ServeDir;
use tracing::Instrument;
use uuid::Uuid;

pub type FormMap = axum::Form<HashMap<String, String>>;
pub type QueryMap = axum::extract::Query<HashMap<String, String>>;

pub const SESSION_COOKIE: &str = "ced_session";
const SEED_COOKIE: &str = "ced_seed";

#[derive(Clone)]
pub struct Csrf(pub String);

pub fn field<'a>(m: &'a HashMap<String, String>, k: &str) -> &'a str {
    m.get(k).map_or("", |s| s.trim())
}
pub fn uuid_field(m: &HashMap<String, String>, k: &str) -> Option<Uuid> {
    Uuid::parse_str(field(m, k)).ok()
}

pub fn cookie(st: &AppState, name: &'static str, value: String) -> Cookie<'static> {
    let mut c = Cookie::new(name, value);
    c.set_path("/");
    c.set_http_only(true);
    if st.cfg.cross_site_cookies {
        c.set_same_site(SameSite::None);
        c.set_secure(true);
        c.set_partitioned(true);
    } else {
        c.set_same_site(SameSite::Lax);
        c.set_secure(st.cfg.production);
    }
    c
}

fn csrf_token(secret: &str, seed: &str, session: &str) -> String {
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(secret.as_bytes())
        .expect("HMAC aceita qualquer tamanho");
    mac.update(seed.as_bytes());
    mac.update(b"|");
    mac.update(session.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Identificador, status e tempo de cada requisição. Registra o modelo da rota
/// (ex.: `/transactions/{id}`), nunca o endereço real, parâmetros, cookies ou corpo.
async fn observe(req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or("(outra)", |p| p.as_str())
        .to_string();
    let method = req.method().clone();
    let id = Uuid::new_v4().simple().to_string();
    let span = tracing::info_span!("req", id = %id);
    let start = std::time::Instant::now();
    let mut res = next.run(req).instrument(span.clone()).await;
    let status = res.status().as_u16();
    let ms = start.elapsed().as_millis() as u64;
    let quiet = route == "/health" || route == "/live/version" || route.starts_with("/static");
    span.in_scope(|| {
        if status >= 500 {
            tracing::error!(%method, route, status, ms, "requisição");
        } else if !quiet {
            tracing::info!(%method, route, status, ms, "requisição");
        }
    });
    if let Ok(v) = HeaderValue::from_str(&id) {
        res.headers_mut().insert("x-request-id", v);
    }
    res
}

/// CSRF (token ligado à sessão) e cabeçalhos de segurança.
async fn guard(
    State(st): State<AppState>,
    jar: CookieJar,
    mut req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let is_static = path.starts_with("/static/")
        || path == "/health"
        || path == "/sw.js"
        || path == "/manifest.webmanifest";
    let existing = jar.get(SEED_COOKIE).map(|c| c.value().to_string());
    let seed = existing.clone().unwrap_or_else(random_token);
    let session = jar
        .get(SESSION_COOKIE)
        .map(|c| c.value().to_string())
        .unwrap_or_default();
    let token = csrf_token(&st.cfg.secret, &seed, &session);
    // Envio de arquivo: o token vai no cabeçalho (outra origem não consegue defini-lo).
    let header_token = req
        .headers()
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|sent| same(sent, &token));
    if req.method() == Method::POST && !path.starts_with("/webhooks/") && !header_token {
        let (parts, body) = req.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, 64 * 1024).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let sent = url::form_urlencoded::parse(&bytes)
            .find(|(k, _)| k == "_csrf")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        if !same(&sent, &token) {
            return error_page(
                StatusCode::FORBIDDEN,
                "Sua sessão de formulário expirou. Volte, recarregue a página e tente novamente.",
            );
        }
        req = Request::from_parts(parts, Body::from(bytes));
    }
    req.extensions_mut().insert(Csrf(token));
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    let ancestors = if st.cfg.cross_site_cookies {
        "frame-ancestors 'self' https://*.replit.dev https://*.replit.com https://replit.com"
    } else {
        "frame-ancestors 'none'"
    };
    if let Ok(v) = HeaderValue::from_str(&format!(
        "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'; form-action 'self'; base-uri 'none'; {ancestors}"
    )) {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    if st.cfg.production {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    if is_static {
        // Sempre revalidar: um app.js antigo não pode sobreviver a uma atualização.
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    } else {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if existing.is_none() {
            if let Ok(v) = HeaderValue::from_str(&cookie(&st, SEED_COOKIE, seed).to_string()) {
                h.append(header::SET_COOKIE, v);
            }
        }
    }
    res
}

/// Arquivos públicos guardados pelo service worker; mudar qualquer um gera uma versão nova.
const SHELL: [&str; 7] = [
    "sw.js",
    "app.css",
    "app.js",
    "icon-192.png",
    "icon-512.png",
    "offline.html",
    "unconfirmed.html",
];

async fn service_worker(State(st): State<AppState>) -> Response {
    let dir = std::path::Path::new(&st.cfg.static_dir);
    let mut hash = <sha2::Sha256 as sha2::Digest>::new();
    let mut script = String::new();
    for name in SHELL {
        let Ok(bytes) = tokio::fs::read(dir.join(name)).await else {
            return StatusCode::NOT_FOUND.into_response();
        };
        if name == "sw.js" {
            script = String::from_utf8_lossy(&bytes).into_owned();
        }
        sha2::Digest::update(&mut hash, &bytes);
    }
    let version = hex::encode(sha2::Digest::finalize(hash));
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        script.replace("__VERSION__", &version[..12]),
    )
        .into_response()
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorTemplate<'a> {
    message: &'a str,
}
pub fn error_page(status: StatusCode, message: &str) -> Response {
    let body = ErrorTemplate { message }
        .render()
        .unwrap_or_else(|_| message.to_string());
    (status, Html(body)).into_response()
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        if let AppError::Internal(e) = &self {
            // Somente o tipo do erro; nunca dados da requisição.
            tracing::error!(
                "erro interno: {}",
                e.to_string().lines().next().unwrap_or_default()
            );
        }
        error_page(self.status(), &self.message())
    }
}

pub fn render<T: Template>(t: T) -> Result<Response> {
    Ok(Html(t.render().map_err(anyhow::Error::from)?).into_response())
}

/// Usuário autenticado (com ou sem casa ativa).
pub struct User {
    pub id: Uuid,
    pub name: String,
    pub session_hash: String,
    pub household: Option<Uuid>,
}

fn login_redirect(parts: &Parts) -> Response {
    let dest = parts
        .uri
        .path_and_query()
        .map_or("/dashboard", |p| p.as_str());
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("next", dest)
        .finish();
    Redirect::to(&format!("/login?{q}")).into_response()
}

impl FromRequestParts<AppState> for User {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut Parts,
        st: &AppState,
    ) -> std::result::Result<Self, Response> {
        let jar = CookieJar::from_headers(&parts.headers);
        let Some(token) = jar.get(SESSION_COOKIE).map(|c| c.value().to_string()) else {
            return Err(login_redirect(parts));
        };
        let hash = sha(&token);
        let row: Option<(Uuid, String, Option<Uuid>)> = sqlx::query_as(
            "SELECT u.id, u.name, s.household_id FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.token_hash=$1 AND s.expires_at > now()",
        )
        .bind(&hash)
        .fetch_optional(&st.db)
        .await
        .map_err(|e| AppError::from(e).into_response())?;
        match row {
            Some((id, name, household)) => Ok(User {
                id,
                name,
                session_hash: hash,
                household,
            }),
            None => Err(login_redirect(parts)),
        }
    }
}

/// Membro ativo da casa escolhida. Todo acesso a dados passa por aqui.
pub struct House {
    pub actor: Actor,
    pub user_name: String,
    pub name: String,
    pub admin: bool,
    pub version: i64,
}

impl FromRequestParts<AppState> for House {
    type Rejection = Response;
    async fn from_request_parts(
        parts: &mut Parts,
        st: &AppState,
    ) -> std::result::Result<Self, Response> {
        let user = User::from_request_parts(parts, st).await?;
        let choose = || {
            let dest = parts
                .uri
                .path_and_query()
                .map_or("/dashboard", |p| p.as_str());
            let q = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("next", dest)
                .finish();
            Redirect::to(&format!("/households?{q}")).into_response()
        };
        let Some(hid) = user.household else {
            return Err(choose());
        };
        let row: Option<(String, String, i64)> = sqlx::query_as(
            "SELECT m.role, h.name, h.version FROM members m JOIN households h ON h.id=m.household_id WHERE m.household_id=$1 AND m.user_id=$2 AND m.active",
        )
        .bind(hid)
        .bind(user.id)
        .fetch_optional(&st.db)
        .await
        .map_err(|e| AppError::from(e).into_response())?;
        match row {
            Some((role, name, version)) => Ok(House {
                actor: Actor {
                    household: hid,
                    user: user.id,
                },
                user_name: user.name,
                name,
                admin: role == "admin",
                version,
            }),
            None => Err(choose()),
        }
    }
}

/// Dados comuns do layout.
pub struct Page {
    pub title: String,
    pub nav: &'static str,
    pub csrf: String,
    pub house: String,
    pub user: String,
    pub admin: bool,
    pub version: i64,
    pub flash: String,
}

pub fn flash(code: &str) -> &'static str {
    match code {
        "salvo" => "Salvo com sucesso.",
        "excluido" => "Excluído. Você pode desfazer na lixeira.",
        "restaurado" => "Lançamento restaurado.",
        "pago" => "Pagamento registrado.",
        "revogado" => "Acesso revogado.",
        _ => "",
    }
}

impl Page {
    pub fn new(
        h: &House,
        csrf: &Csrf,
        title: impl Into<String>,
        nav: &'static str,
        ok: &str,
    ) -> Self {
        Page {
            title: title.into(),
            nav,
            csrf: csrf.0.clone(),
            house: h.name.clone(),
            user: h.user_name.clone(),
            admin: h.admin,
            version: h.version,
            flash: flash(ok).into(),
        }
    }
}

/// Destino interno seguro após login.
pub fn safe_next(next: &str) -> &str {
    if next.starts_with('/')
        && !next.starts_with("//")
        && !next.contains('\\')
        && !next.chars().any(char::is_control)
    {
        next
    } else {
        "/dashboard"
    }
}

async fn health(State(st): State<AppState>) -> Response {
    match sqlx::query("SELECT 1").execute(&st.db).await {
        Ok(_) => Json(serde_json::json!({"status": "ok"})).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"status": "database_unavailable"})),
        )
            .into_response(),
    }
}

async fn live(house: House) -> Json<serde_json::Value> {
    Json(serde_json::json!({"version": house.version}))
}

#[derive(Template)]
#[template(path = "more.html")]
struct MoreTemplate {
    p: Page,
}
async fn more(house: House, Extension(csrf): Extension<Csrf>) -> Result<Response> {
    render(MoreTemplate {
        p: Page::new(&house, &csrf, "Mais", "more", ""),
    })
}

pub fn router(st: AppState) -> Router {
    let static_dir = st.cfg.static_dir.clone();
    let file = |name: &str| tower_http::services::ServeFile::new(format!("{static_dir}/{name}"));
    let mut app = Router::new()
        .route("/", get(|| async { Redirect::to("/dashboard") }))
        .route("/health", get(health))
        .route("/live/version", get(live))
        .route("/more", get(more))
        .route("/login", get(auth::login_page).post(auth::login))
        .route("/register", get(auth::register_page).post(auth::register))
        .route("/logout", post(auth::logout))
        .route("/forgot", get(auth::forgot_page))
        .route("/reset", get(auth::reset_page).post(auth::reset))
        .route(
            "/account",
            get(auth::account_page).post(auth::change_password),
        )
        .route(
            "/account/sessions/end-others",
            post(auth::end_other_sessions),
        )
        .route("/account/sessions/{id}/end", post(auth::end_session))
        .route(
            "/households",
            get(auth::households).post(auth::create_household),
        )
        .route("/households/select", post(auth::select_household))
        .route("/join", get(auth::join_page).post(auth::join))
        .route("/dashboard", get(dashboard::dashboard))
        .route(
            "/transactions",
            get(transactions::list_all).post(transactions::create),
        )
        .route("/expenses", get(transactions::list_expenses))
        .route("/income", get(transactions::list_income))
        .route("/transactions/new", get(transactions::new_page))
        .route(
            "/transactions/{id}",
            get(transactions::show).post(transactions::update),
        )
        .route(
            "/transactions/{id}/{action}",
            get(transactions::confirm_delete).post(transactions::action),
        )
        .route("/budget", get(planning::budget).post(planning::set_budget))
        .route("/recurrences", post(planning::create_recurrence))
        .route("/recurrences/{id}/end", post(planning::end_recurrence))
        .route("/cards", get(planning::cards).post(planning::create_card))
        .route("/cards/suggest", get(planning::suggest))
        .route("/cards/{id}/archive", post(planning::archive_card))
        .route("/invoices/{id}/pay", post(planning::pay_invoice))
        .route("/goals", get(planning::goals).post(planning::create_goal))
        .route("/goals/{id}/{action}", post(planning::goal_action))
        .route("/reports", get(reports::reports))
        .route("/reports/export.csv", get(reports::export_csv))
        .route("/reports/export.xlsx", get(reports::export_xlsx))
        .route("/settings", get(settings::page))
        .route("/settings/{action}", post(settings::action))
        .route(
            "/webhooks/evolution",
            post(hooks::evolution_webhook).layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .nest_service("/static", ServeDir::new(&static_dir))
        .route("/sw.js", get(service_worker))
        .route_service("/manifest.webmanifest", file("manifest.webmanifest"));
    if st.cfg.simulator && !st.cfg.production {
        app = app
            .route(
                "/dev/simulator",
                get(hooks::simulator).post(hooks::simulate),
            )
            .route(
                "/dev/simulator/audio",
                post(hooks::simulate_audio).layer(DefaultBodyLimit::max(st.cfg.audio_max_bytes)),
            );
    }
    app.fallback(|| async { error_page(StatusCode::NOT_FOUND, "Página não encontrada.") })
        .layer(middleware::from_fn_with_state(st.clone(), guard))
        .layer(middleware::from_fn(observe))
        .with_state(st)
}
