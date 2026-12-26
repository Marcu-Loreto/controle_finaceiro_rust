use super::*;
use crate::household;
use axum::extract::Query;
use axum::http::HeaderMap;

#[derive(Template)]
#[template(path = "auth.html")]
struct AuthTemplate {
    register: bool,
    csrf: String,
    next: String,
    next_q: String,
    error: String,
    name: String,
    email: String,
}

pub async fn login_page(Extension(csrf): Extension<Csrf>, Query(q): QueryMap) -> Result<Response> {
    render(AuthTemplate {
        register: false,
        csrf: csrf.0,
        next_q: encode(safe_next(field(&q, "next"))),
        next: safe_next(field(&q, "next")).into(),
        error: String::new(),
        name: String::new(),
        email: String::new(),
    })
}
pub async fn register_page(
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    render(AuthTemplate {
        register: true,
        csrf: csrf.0,
        next_q: encode(safe_next(field(&q, "next"))),
        next: safe_next(field(&q, "next")).into(),
        error: String::new(),
        name: String::new(),
        email: String::new(),
    })
}

fn origin(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .unwrap_or("local")
        .trim()
        .to_string()
}

async fn start_session(st: &AppState, jar: CookieJar, user: Uuid, next: &str) -> Result<Response> {
    let token = random_token();
    // Casa única é selecionada automaticamente; com várias, a pessoa escolhe.
    let houses: Vec<Uuid> =
        sqlx::query_scalar("SELECT household_id FROM members WHERE user_id=$1 AND active")
            .bind(user)
            .fetch_all(&st.db)
            .await?;
    let only = (houses.len() == 1).then(|| houses[0]);
    sqlx::query("INSERT INTO sessions (token_hash,user_id,household_id,expires_at) VALUES ($1,$2,$3,now()+interval '30 days')")
        .bind(sha(&token))
        .bind(user)
        .bind(only)
        .execute(&st.db)
        .await?;
    let mut c = cookie(st, SESSION_COOKIE, token);
    c.set_max_age(Some(time::Duration::days(30)));
    Ok((jar.add(c), Redirect::to(safe_next(next))).into_response())
}

pub async fn login(
    State(st): State<AppState>,
    jar: CookieJar,
    headers: HeaderMap,
    Extension(csrf): Extension<Csrf>,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let next = safe_next(field(&f, "next")).to_string();
    match household::authenticate(
        &st.db,
        field(&f, "email"),
        f.get("password").map_or("", String::as_str),
        &origin(&headers),
    )
    .await
    {
        Ok(user) => start_session(&st, jar, user, &next).await,
        Err(e @ (AppError::Invalid(_) | AppError::TooMany)) => {
            let page = render(AuthTemplate {
                register: false,
                csrf: csrf.0,
                next_q: encode(&next),
                next,
                error: e.message(),
                name: String::new(),
                email: field(&f, "email").into(),
            })?;
            Ok((e.status(), page).into_response())
        }
        Err(e) => Err(e),
    }
}

pub async fn register(
    State(st): State<AppState>,
    jar: CookieJar,
    headers: HeaderMap,
    Extension(csrf): Extension<Csrf>,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let next = safe_next(field(&f, "next")).to_string();
    let key = format!("register:{}", sha(&origin(&headers)));
    household::rate_limit(&st.db, &key, 20).await?;
    household::record_attempt(&st.db, &key).await?;
    match household::register(
        &st.db,
        field(&f, "name"),
        field(&f, "email"),
        f.get("password").map_or("", String::as_str),
    )
    .await
    {
        Ok(user) => start_session(&st, jar, user, &next).await,
        Err(e @ AppError::Invalid(_)) => {
            let page = render(AuthTemplate {
                register: true,
                csrf: csrf.0,
                next_q: encode(&next),
                next,
                error: e.message(),
                name: field(&f, "name").into(),
                email: field(&f, "email").into(),
            })?;
            Ok((e.status(), page).into_response())
        }
        Err(e) => Err(e),
    }
}

pub async fn logout(State(st): State<AppState>, jar: CookieJar, user: User) -> Result<Response> {
    sqlx::query("DELETE FROM sessions WHERE token_hash=$1")
        .bind(user.session_hash)
        .execute(&st.db)
        .await?;
    let c = cookie(&st, SESSION_COOKIE, String::new());
    Ok((jar.remove(c), Redirect::to("/login")).into_response())
}

#[derive(Template)]
#[template(path = "households.html")]
struct HouseholdsTemplate {
    csrf: String,
    next: String,
    user: String,
    houses: Vec<(Uuid, String, String)>,
}

pub async fn households(
    State(st): State<AppState>,
    user: User,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    let houses: Vec<(Uuid, String, String)> = sqlx::query_as("SELECT h.id, h.name, m.role FROM members m JOIN households h ON h.id=m.household_id WHERE m.user_id=$1 AND m.active ORDER BY h.name")
        .bind(user.id)
        .fetch_all(&st.db)
        .await?;
    render(HouseholdsTemplate {
        csrf: csrf.0,
        next: safe_next(field(&q, "next")).into(),
        user: user.name,
        houses,
    })
}

async fn activate(st: &AppState, user: &User, hid: Uuid) -> Result<()> {
    household::role(&mut *st.db.acquire().await?, hid, user.id).await?;
    sqlx::query("UPDATE sessions SET household_id=$2 WHERE token_hash=$1")
        .bind(&user.session_hash)
        .bind(hid)
        .execute(&st.db)
        .await?;
    Ok(())
}

pub async fn create_household(
    State(st): State<AppState>,
    user: User,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let hid = household::create_household(&st.db, user.id, field(&f, "name")).await?;
    activate(&st, &user, hid).await?;
    Ok(Redirect::to("/dashboard?ok=salvo").into_response())
}

pub async fn select_household(
    State(st): State<AppState>,
    user: User,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let hid = uuid_field(&f, "household").ok_or(AppError::NotFound)?;
    activate(&st, &user, hid).await?;
    Ok(Redirect::to(safe_next(field(&f, "next"))).into_response())
}

#[derive(Template)]
#[template(path = "join.html")]
struct JoinTemplate {
    csrf: String,
    user: String,
}

// O código vai no fragmento (#) do link e não chega a servidores nem logs.
pub async fn join_page(user: User, Extension(csrf): Extension<Csrf>) -> Result<Response> {
    render(JoinTemplate {
        csrf: csrf.0,
        user: user.name,
    })
}

pub async fn join(
    State(st): State<AppState>,
    user: User,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let key = format!("invite:{}", user.id);
    household::rate_limit(&st.db, &key, 10).await?;
    household::record_attempt(&st.db, &key).await?;
    let hid = household::accept_invite(&st.db, user.id, field(&f, "code")).await?;
    activate(&st, &user, hid).await?;
    Ok(Redirect::to("/dashboard?ok=salvo").into_response())
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
