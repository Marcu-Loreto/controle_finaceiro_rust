//! Jornada de homologação da Especificação v1.0 e baixas parciais.
mod common;
use casa_em_dia::{dates, finance, jobs};
use common::*;
use serde_json::json;

async fn say(app: &App, id: &str, phone: &str, text: &str) -> String {
    let last = count(app, "SELECT COALESCE(max(id),0) FROM outbox").await;
    let body = json!({"event": "messages.upsert", "instance": "casa", "data": {"key": {"remoteJid": format!("{phone}@s.whatsapp.net"), "fromMe": false, "id": id}, "message": {"conversation": text}}});
    let r = reqwest::Client::new()
        .post(format!("{}/webhooks/evolution", app.url))
        .header("x-webhook-secret", SECRET)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    while jobs::process_next_event(&app.st).await.unwrap() {}
    sqlx::query_scalar::<_, String>("SELECT body FROM outbox WHERE id > $1 ORDER BY id")
        .bind(last)
        .fetch_all(&app.st.db)
        .await
        .unwrap()
        .join("\n")
}

async fn link_phone(app: &App, admin: &Browser, user: uuid::Uuid, phone: &str, msg: &str) {
    let page = admin
        .post(
            "/settings/phone",
            &[("user", &user.to_string()), ("phone", phone)],
        )
        .await
        .body;
    let code = page.split("VINCULAR ").nth(1).expect("código")[..6].to_string();
    assert!(
        say(app, msg, &format!("55{phone}"), &format!("VINCULAR {code}"))
            .await
            .contains("vinculado")
    );
}

async fn totals(app: &App, house: uuid::Uuid) -> finance::Totals {
    let today = dates::today();
    finance::month_totals(&mut app.st.db.acquire().await.unwrap(), house, today, today)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn reference_journey() {
    let app = spawn().await;
    // 1. Casa, convite e R$ 3.000 recebidos.
    let admin = owner(&app, "Ana").await;
    let (member, member_id) = register(&app, "Beto").await;
    let invite = admin
        .web
        .post("/settings/invite", &[("role", "member")])
        .await
        .body;
    let token = invite
        .split("/join#")
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap()
        .to_string();
    member.ok("/join", &[("code", &token)]).await;
    let salary = category(&app, admin.house, "salário").await;
    admin
        .web
        .ok(
            "/transactions",
            &[
                ("kind", "income"),
                ("category", &salary),
                ("amount", "3000"),
            ],
        )
        .await;
    link_phone(&app, &admin.web, member_id, "11988887777", "L1").await;
    link_phone(&app, &admin.web, admin.id, "11999990000", "L2").await;

    // 2. "mercado 250" pergunta o pagamento; nada muda antes de confirmar.
    assert!(
        say(&app, "J1", "5511988887777", "mercado 250")
            .await
            .contains("Como foi o pagamento")
    );
    assert!(
        say(&app, "J2", "5511988887777", "Pix")
            .await
            .contains("R$ 250,00")
    );
    assert_eq!(totals(&app, admin.house).await.realized(), 300_000);
    assert!(
        admin
            .web
            .get("/dashboard")
            .await
            .body
            .contains("R$ 3.000,00")
    );

    // 3. Confirmação: os dois painéis e o extrato.
    assert!(
        say(&app, "J3", "5511988887777", "confirmar")
            .await
            .starts_with("Salvo")
    );
    for web in [&admin.web, &member] {
        let page = web.get("/dashboard").await.body;
        assert!(page.contains("R$ 2.750,00") && page.contains("8,33%"));
    }
    let extract = admin.web.get("/expenses").await.body;
    for expected in ["supermercado", "resp. Beto", "via WhatsApp"] {
        assert!(
            extract.to_lowercase().contains(&expected.to_lowercase()),
            "extrato sem {expected}"
        );
    }

    // 4. Consulta com link filtrado que mostra exatamente uma despesa.
    let answer = say(
        &app,
        "J4",
        "5511999990000",
        "quanto gastamos de supermercado?",
    )
    .await;
    assert!(answer.contains("R$ 250,00"), "{answer}");
    let path = answer
        .split("https://casa.exemplo")
        .nth(1)
        .expect("link")
        .split_whitespace()
        .next()
        .unwrap()
        .to_string();
    assert!(
        path.starts_with("/transactions?") && path.contains("category="),
        "{path}"
    );
    let page = admin.web.get(&path).await.body;
    assert_eq!(page.matches("<li class=\"expense\">").count(), 1);
    assert!(page.contains("Despesas: <strong>R$ 250,00"));

    // O link sobrevive ao login.
    let anon = Browser::new(&app);
    let redirect = anon.get(&path).await.location;
    assert!(
        redirect.starts_with("/login?next=%2Ftransactions"),
        "{redirect}"
    );
    let back = anon
        .ok(
            "/login",
            &[
                ("email", "ana@exemplo.test"),
                ("password", "senha-bem-longa-123"),
                ("next", &path),
            ],
        )
        .await;
    assert_eq!(back.location, path);

    // RF-06: o arquivo filtrado tem o mesmo total da consulta.
    let csv = admin
        .web
        .get(&path.replace("/transactions", "/reports/export.csv"))
        .await
        .body;
    assert_eq!(csv.lines().count(), 2, "{csv}");
    assert!(csv.contains("250,00"));

    // 5. A confirmação original chega de novo: nada muda.
    say(&app, "J3", "5511988887777", "confirmar").await;
    assert_eq!(totals(&app, admin.house).await.realized(), 275_000);
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM transactions WHERE kind='expense'"
        )
        .await,
        1
    );
    assert!(
        say(
            &app,
            "J5",
            "5511999990000",
            "quanto gastamos de supermercado?"
        )
        .await
        .contains("R$ 250,00")
    );
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn partial_payments_of_bills_and_invoices() {
    let app = spawn().await;
    let p = owner(&app, "Caio").await;
    let rent = category(&app, p.house, "aluguel").await;
    p.web
        .ok(
            "/transactions",
            &[
                ("kind", "expense"),
                ("category", &rent),
                ("amount", "100"),
                ("payment", "boleto"),
                ("status", "planned"),
            ],
        )
        .await;
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM transactions")
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    let path = format!("/transactions/{id}/partial");
    let before = totals(&app, p.house).await.projected();

    assert_eq!(
        p.web
            .post(&path, &[("amount", "100"), ("version", "1")])
            .await
            .status,
        422
    );
    p.web.ok(&path, &[("amount", "40"), ("version", "1")]).await;
    assert_eq!(
        p.web
            .post(&path, &[("amount", "40"), ("version", "1")])
            .await
            .status,
        422,
        "reenvio"
    );
    let t = totals(&app, p.house).await;
    assert_eq!(
        (t.paid, t.pending_expense, t.projected()),
        (4000, 6000, before)
    );
    assert!(p.web.get("/expenses").await.body.contains("saldo restante"));

    // Excluir qualquer parte exclui o compromisso inteiro; restaurar devolve tudo.
    p.web.ok(&format!("/transactions/{id}/delete"), &[]).await;
    let t = totals(&app, p.house).await;
    assert_eq!((t.paid, t.pending_expense), (0, 0));
    p.web.ok(&format!("/transactions/{id}/restore"), &[]).await;
    p.web.ok(&format!("/transactions/{id}/settle"), &[]).await;
    let t = totals(&app, p.house).await;
    assert_eq!((t.paid, t.pending_expense), (10_000, 0));

    // Fatura em parte: a soma da compra não muda e não há segunda despesa.
    p.web
        .ok(
            "/cards",
            &[("nickname", "Azul"), ("closing", "10"), ("due", "17")],
        )
        .await;
    let card = sqlx::query_scalar::<_, uuid::Uuid>("SELECT id FROM cards")
        .fetch_one(&app.st.db)
        .await
        .unwrap()
        .to_string();
    let fun = category(&app, p.house, "lazer").await;
    p.web
        .ok(
            "/transactions",
            &[
                ("kind", "expense"),
                ("category", &fun),
                ("amount", "90"),
                ("payment", "credito"),
                ("card", &card),
            ],
        )
        .await;
    let invoice: uuid::Uuid = sqlx::query_scalar("SELECT id FROM invoices")
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    let pay = format!("/invoices/{invoice}/pay");
    p.web.ok(&pay, &[("amount", "30"), ("open", "9000")]).await;
    assert_eq!(
        p.web
            .post(&pay, &[("amount", "30"), ("open", "9000")])
            .await
            .status,
        422,
        "reenvio"
    );
    assert_eq!(totals(&app, p.house).await.paid, 13_000);
    assert_eq!(
        count(
            &app,
            "SELECT sum(amount_cents)::bigint FROM transactions WHERE invoice_id IS NOT NULL"
        )
        .await,
        9000
    );
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM invoices WHERE paid_on IS NOT NULL"
        )
        .await,
        0
    );
    let report = p
        .web
        .get("/transactions?basis=consumption&kind=expense")
        .await
        .body;
    assert!(report.contains("Despesas: <strong>R$ 190,00"));
    p.web.ok(&pay, &[("open", "6000")]).await;
    assert_eq!(totals(&app, p.house).await.paid, 19_000);
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM invoices WHERE paid_on IS NOT NULL"
        )
        .await,
        1
    );

    // Outra casa não consegue baixar parte da conta.
    let eva = owner(&app, "Eva").await;
    assert_eq!(
        eva.web
            .post(&path, &[("amount", "1"), ("version", "1")])
            .await
            .status,
        404
    );
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn limit_alert_reaches_only_subscribers_once() {
    let app = spawn().await;
    let p = owner(&app, "Dani").await;
    let (other, _) = register(&app, "Edu").await;
    let invite = p
        .web
        .post("/settings/invite", &[("role", "member")])
        .await
        .body;
    let token = invite
        .split("/join#")
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap()
        .to_string();
    other.ok("/join", &[("code", &token)]).await;
    p.web.ok("/settings/preferences", &[("limit", "on")]).await;
    let cat = category(&app, p.house, "lanche").await;
    p.web
        .ok("/budget", &[("category", &cat), ("limit", "10")])
        .await;
    assert_eq!(jobs::run_alerts(&app.st, dates::today()).await.unwrap(), 0);
    p.web
        .ok(
            "/transactions",
            &[
                ("kind", "expense"),
                ("category", &cat),
                ("amount", "15"),
                ("payment", "pix"),
            ],
        )
        .await;
    assert_eq!(jobs::run_alerts(&app.st, dates::today()).await.unwrap(), 1);
    assert_eq!(jobs::run_alerts(&app.st, dates::today()).await.unwrap(), 0);
    assert_eq!(count(&app, "SELECT count(*) FROM notifications").await, 1);
}
