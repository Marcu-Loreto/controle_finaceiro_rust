//! PWA: manifesto, service worker, cabeçalhos de cache e envio repetido.
mod common;
use common::*;

#[tokio::test]
async fn manifest_worker_and_cache_headers() {
    let app = spawn().await;
    let http = reqwest::Client::new();
    let get = async |path: &str| http.get(format!("{}{path}", app.url)).send().await.unwrap();

    let res = get("/manifest.webmanifest").await;
    assert_eq!(res.headers()["content-type"], "application/manifest+json");
    let manifest: serde_json::Value = serde_json::from_str(&res.text().await.unwrap()).unwrap();
    assert_eq!(manifest["id"], "/dashboard");
    assert_eq!(manifest["display"], "standalone");
    assert_eq!(manifest["lang"], "pt-BR");
    let icons = manifest["icons"].as_array().unwrap();
    for size in ["192x192", "512x512"] {
        assert!(
            icons
                .iter()
                .any(|i| i["sizes"] == size && i["purpose"] == "maskable")
        );
    }

    let res = get("/sw.js").await;
    assert_eq!(res.headers()["cache-control"], "no-cache");
    assert!(res.headers().get("set-cookie").is_none());
    let worker = res.text().await.unwrap();
    assert!(!worker.contains("__VERSION__"));

    // Tudo o que o service worker guarda é público, estático e existe.
    let list = worker.split("const ASSETS = [").nth(1).unwrap();
    let list = list.split(']').next().unwrap();
    for path in list.split('"').skip(1).step_by(2) {
        assert!(path.starts_with("/static/"), "{path}");
        let res = get(path).await;
        assert_eq!(res.status(), 200, "{path}");
        assert!(res.headers().get("set-cookie").is_none(), "{path}");
    }
    assert_eq!(get("/static/apple-touch-icon.png").await.status(), 200);
}

#[tokio::test]
async fn private_pages_are_not_stored_and_repeated_submits_do_not_duplicate() {
    let app = spawn().await;
    let (web, _) = register(&app, "Marina").await;
    web.ok("/households", &[("name", "Casa da Marina")]).await;
    for path in ["/dashboard", "/transactions", "/reports", "/more"] {
        let res = web
            .http
            .get(format!("{}{path}", app.url))
            .send()
            .await
            .unwrap();
        assert_eq!(res.headers()["cache-control"], "no-store", "{path}");
    }
    let count = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM transactions")
            .fetch_one(&app.st.db)
            .await
            .unwrap()
    };
    let idem = uuid::Uuid::new_v4().to_string();
    let form = |amount: &'static str| {
        [
            ("kind", "expense"),
            ("amount", amount),
            ("date", "2026-12-27"),
            ("idem", idem.as_str()),
        ]
        .map(|(k, v)| (k, v.to_string()))
    };
    let category: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM categories WHERE kind='expense' LIMIT 1")
            .fetch_one(&app.st.db)
            .await
            .unwrap();
    let send = async |amount: &'static str| {
        let mut data: Vec<(&str, String)> = form(amount).to_vec();
        data.push(("category", category.to_string()));
        data.push(("status", "settled".into()));
        data.push(("payment", "pix".into()));
        let data: Vec<(&str, &str)> = data.iter().map(|(k, v)| (*k, v.as_str())).collect();
        web.post("/transactions", &data).await
    };

    // Duplo toque simultâneo e reenvio posterior: um lançamento só.
    let (a, b) = tokio::join!(send("12,34"), send("12,34"));
    assert!(a.status == 303 || b.status == 303);
    assert_eq!(send("12,34").await.status, 303);
    assert_eq!(count().await, 1);

    // Mesmo formulário com outro valor: avisa em vez de dizer "salvo".
    let changed = send("99,00").await;
    assert_ne!(changed.status, 303);
    assert!(
        changed.body.contains("já tinha sido salvo"),
        "{}",
        changed.body
    );
    assert_eq!(count().await, 1);

    // Sem token CSRF, nada é gravado.
    let res = web
        .http
        .post(format!("{}/transactions", app.url))
        .form(&[("kind", "expense"), ("amount", "1"), ("_csrf", "errado")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

#[tokio::test]
async fn expired_session_asks_for_login_again() {
    let app = spawn().await;
    let (web, _) = register(&app, "Marina").await;
    web.ok("/households", &[("name", "Casa da Marina")]).await;
    let res = web
        .http
        .get(format!("{}/dashboard", app.url))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().contains_key("x-request-id"));
    sqlx::query("UPDATE sessions SET expires_at = now() - interval '1 second'")
        .execute(&app.st.db)
        .await
        .unwrap();
    let res = web.get("/dashboard").await;
    assert_eq!(res.status, 303);
    assert!(res.location.starts_with("/login"), "{}", res.location);
}
