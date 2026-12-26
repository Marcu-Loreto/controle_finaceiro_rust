//! Troca e recuperação de senha.
mod common;
use common::*;

const OLD: &str = "senha-bem-longa-123";
const NEW: &str = "outra-senha-longa-456";

async fn login(app: &App, name: &str, password: &str) -> (Browser, u16) {
    let web = Browser::new(app);
    let email = format!("{}@exemplo.test", name.to_lowercase());
    let status = web
        .post("/login", &[("email", &email), ("password", password)])
        .await
        .status;
    (web, status)
}

async fn signed_in(web: &Browser) -> bool {
    web.get("/account").await.status == 200
}

async fn join(app: &App, admin: &Person, name: &str) -> (Browser, uuid::Uuid) {
    let (web, id) = register(app, name).await;
    let page = admin
        .web
        .post("/settings/invite", &[("role", "member")])
        .await
        .body;
    let token = page.split("/join#").nth(1).unwrap()[..64].to_string();
    web.ok("/join", &[("code", &token)]).await;
    (web, id)
}

async fn link(admin: &Browser, user: uuid::Uuid) -> (u16, String) {
    let r = admin
        .post("/settings/password-reset", &[("user", &user.to_string())])
        .await;
    let token = r
        .body
        .split("/reset#")
        .nth(1)
        .map(|s| s[..64].to_string())
        .unwrap_or_default();
    (r.status, token)
}

async fn reset(app: &App, code: &str, password: &str) -> Reply {
    Browser::new(app)
        .post(
            "/reset",
            &[
                ("code", code),
                ("password", password),
                ("confirm", password),
            ],
        )
        .await
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn change_password_ends_other_sessions() {
    let app = spawn().await;
    let (web, _) = register(&app, "Ana").await;
    let (other, status) = login(&app, "Ana", OLD).await;
    assert_eq!(status, 303);
    assert!(signed_in(&other).await);

    for (current, password, confirm) in [
        ("senha-errada-000", NEW, NEW),
        (OLD, "curta", "curta"),
        (OLD, NEW, "nao-confere-000"),
    ] {
        let form = [
            ("current", current),
            ("password", password),
            ("confirm", confirm),
        ];
        assert_eq!(web.post("/account", &form).await.status, 422);
    }
    assert!(signed_in(&other).await);

    web.ok(
        "/account",
        &[("current", OLD), ("password", NEW), ("confirm", NEW)],
    )
    .await;
    assert!(signed_in(&web).await);
    assert!(!signed_in(&other).await);
    assert_eq!(login(&app, "Ana", OLD).await.1, 422);
    assert_eq!(login(&app, "Ana", NEW).await.1, 303);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn admin_link_is_single_use_and_ends_all_sessions() {
    let app = spawn().await;
    let admin = owner(&app, "Ana").await;
    let (member, id) = join(&app, &admin, "Beto").await;
    // Quem esqueceu a senha costuma estar bloqueado por tentativas.
    for _ in 0..5 {
        login(&app, "Beto", "chute-errado-000").await;
    }
    assert_eq!(login(&app, "Beto", OLD).await.1, 429);

    let (_, stale) = link(&admin.web, id).await;
    let (status, token) = link(&admin.web, id).await;
    assert_eq!(status, 200);
    assert_eq!(reset(&app, &stale, NEW).await.status, 422);
    assert_eq!(reset(&app, &token, "curta").await.status, 422);
    let done = reset(&app, &token, NEW).await;
    assert_eq!(
        (done.status, done.location.as_str()),
        (303, "/login?ok=senha")
    );
    assert!(!signed_in(&member).await);
    assert_eq!(reset(&app, &token, OLD).await.status, 422);
    assert_eq!(login(&app, "Beto", NEW).await.1, 303);

    let (_, expired) = link(&admin.web, id).await;
    sqlx::query("UPDATE password_resets SET expires_at=now() - interval '1 second'")
        .execute(&app.st.db)
        .await
        .unwrap();
    assert_eq!(reset(&app, &expired, OLD).await.status, 422);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn admin_cannot_reach_other_households_through_reset() {
    let app = spawn().await;
    let admin = owner(&app, "Ana").await;
    let (member, id) = join(&app, &admin, "Beto").await;
    let stranger = owner(&app, "Caio").await;

    assert_eq!(link(&member, admin.id).await.0, 403);
    assert_eq!(link(&admin.web, admin.id).await.0, 422);
    assert_eq!(link(&admin.web, stranger.id).await.0, 404);

    // Link emitido antes de a pessoa ganhar outra casa deixa de valer.
    let (_, token) = link(&admin.web, id).await;
    member.ok("/households", &[("name", "Casa do Beto")]).await;
    assert_eq!(reset(&app, &token, NEW).await.status, 422);
    assert_eq!(link(&admin.web, id).await.0, 422);
    assert_eq!(login(&app, "Beto", OLD).await.1, 303);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn recovery_does_not_reveal_accounts_and_operator_can_help() {
    let app = spawn().await;
    let (web, _) = register(&app, "Ana").await;
    let anon = Browser::new(&app);
    let page = anon.get("/forgot").await;
    assert_eq!(page.status, 200);
    assert!(!page.body.contains("<form"));
    assert!(anon.get("/login").await.body.contains("/forgot"));

    assert!(
        casa_em_dia::household::operator_password_reset(&app.st.db, "ninguem@exemplo.test")
            .await
            .is_err()
    );
    let token = casa_em_dia::household::operator_password_reset(&app.st.db, " ANA@exemplo.test ")
        .await
        .unwrap();
    assert_eq!(reset(&app, &token, NEW).await.status, 303);
    assert!(!signed_in(&web).await);
    assert_eq!(login(&app, "Ana", NEW).await.1, 303);
}
