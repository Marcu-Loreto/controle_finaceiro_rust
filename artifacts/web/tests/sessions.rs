//! Aparelhos conectados.
mod common;
use common::*;

const PASSWORD: &str = "senha-bem-longa-123";
const PHONE: &str = "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Mobile Safari/537.36";

async fn login(app: &App, name: &str, agent: &str) -> Browser {
    let mut web = Browser::new(app);
    web.http = reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(agent)
        .build()
        .unwrap();
    let email = format!("{}@exemplo.test", name.to_lowercase());
    web.ok("/login", &[("email", &email), ("password", PASSWORD)])
        .await;
    web
}

async fn signed_in(web: &Browser) -> bool {
    web.get("/account").await.status == 200
}

/// Caminhos dos botões "Desconectar" individuais da página.
async fn end_paths(web: &Browser) -> Vec<String> {
    let page = web.get("/account").await.body;
    page.split("action=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().to_string())
        .filter(|a| a.starts_with("/account/sessions/") && a.ends_with("/end"))
        .collect()
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn lists_devices_and_ends_one_or_all_others() {
    let app = spawn().await;
    let (web, id) = register(&app, "Ana").await;
    assert!(end_paths(&web).await.is_empty());
    let phone = login(&app, "Ana", PHONE).await;

    sqlx::query("UPDATE sessions SET created_at='2026-03-10T15:30:00Z' WHERE device <> ''")
        .execute(&app.st.db)
        .await
        .unwrap();
    let page = web.get("/account").await.body;
    assert!(page.contains("Android · Chrome"));
    assert!(page.contains("Entrou em 10/03/2026 às 12:30"));
    assert_eq!(page.matches("Este aparelho").count(), 1);

    let paths = end_paths(&web).await;
    assert_eq!(paths.len(), 1);
    let other = login(&app, "Ana", "outro").await;
    let done = web.ok(&paths[0], &[]).await;
    assert_eq!(done.location, "/account?ok=aparelho");
    assert!(!signed_in(&phone).await);
    assert!(signed_in(&other).await);
    assert!(signed_in(&web).await);

    let third = login(&app, "Ana", PHONE).await;
    web.ok("/account/sessions/end-others", &[]).await;
    assert!(!signed_in(&other).await);
    assert!(!signed_in(&third).await);
    assert!(signed_in(&web).await);
    let left = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sessions WHERE user_id=$1")
        .bind(id)
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    assert_eq!(left, 1);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn only_own_sessions_can_be_ended() {
    let app = spawn().await;
    let (ana, _) = register(&app, "Ana").await;
    let ana_phone = login(&app, "Ana", PHONE).await;
    let (caio, _) = register(&app, "Caio").await;

    let paths = end_paths(&ana).await;
    assert_eq!(caio.post(&paths[0], &[]).await.status, 404);
    caio.ok("/account/sessions/end-others", &[]).await;
    assert!(signed_in(&ana).await);
    assert!(signed_in(&ana_phone).await);

    // A própria sessão não é encerrada por aqui, e sem entrar não há ação.
    let current = &end_paths(&ana_phone).await[0];
    assert_eq!(ana.post(current, &[]).await.status, 404);
    assert!(signed_in(&ana).await);
    let anon = Browser::new(&app);
    let r = anon.post(&paths[0], &[]).await;
    assert!(r.location.starts_with("/login"));
    assert!(signed_in(&ana_phone).await);
}
