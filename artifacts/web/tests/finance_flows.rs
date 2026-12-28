//! Critérios de aceite financeiros e de permissão, pela interface HTTP e banco reais (descartáveis).
mod common;
use casa_em_dia::{dates, finance, jobs};
use chrono::NaiveDate;
use common::*;

const DB: &str = "requer banco descartável: bash scripts/test.sh";

#[allow(clippy::too_many_arguments)]
async fn add(
    app: &App,
    p: &Person,
    kind: &str,
    category_name: &str,
    amount: &str,
    date: NaiveDate,
    status: &str,
    extra: &[(&str, &str)],
) {
    let cat = category(app, p.house, category_name).await;
    let date = dates::iso(date);
    let mut form = vec![
        ("kind", kind),
        ("category", cat.as_str()),
        ("amount", amount),
        ("date", date.as_str()),
        ("status", status),
        ("payment", "pix"),
        ("responsible", "familia"),
    ];
    for e in extra {
        form.retain(|f| f.0 != e.0);
        form.push(*e);
    }
    p.web.ok("/transactions", &form).await;
}

async fn totals(app: &App, p: &Person, month: NaiveDate) -> finance::Totals {
    finance::month_totals(
        &mut app.st.db.acquire().await.unwrap(),
        p.house,
        month,
        dates::today(),
    )
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn acceptance_dashboard_reports_and_exports() {
    let _ = DB;
    let app = spawn().await;
    let p = owner(&app, "Ana").await;
    let today = dates::today();
    add(
        &app,
        &p,
        "income",
        "salário",
        "15.000,00",
        today,
        "settled",
        &[],
    )
    .await;
    add(
        &app,
        &p,
        "expense",
        "aluguel",
        "7000",
        today,
        "settled",
        &[],
    )
    .await;
    add(
        &app,
        &p,
        "expense",
        "outros",
        "3500",
        today,
        "planned",
        &[("description", "=HYPERLINK(\"x\")")],
    )
    .await;

    let page = p.web.get("/dashboard").await.body;
    for expected in [
        "R$ 15.000,00",
        "R$ 7.000,00",
        "R$ 3.500,00",
        "R$ 8.000,00",
        "R$ 4.500,00",
        "46,67%",
        "70,00%",
    ] {
        assert!(page.contains(expected), "painel sem {expected}");
    }
    let report = p.web.get("/reports").await.body;
    for expected in ["R$ 15.000,00", "R$ 7.000,00", "R$ 3.500,00"] {
        assert!(report.contains(expected), "relatório sem {expected}");
    }
    let csv = p.web.get("/reports/export.csv").await;
    assert_eq!(csv.status, 200);
    assert!(csv.body.starts_with('\u{feff}'));
    assert_eq!(csv.body.lines().count(), 4);
    assert!(
        csv.body.contains("\"'=HYPERLINK(\"\"x\"\")\""),
        "fórmula deve ser neutralizada: {}",
        csv.body
    );
    let filtered = p.web.get("/reports/export.csv?status=planned").await;
    assert_eq!(filtered.body.lines().count(), 2);
    let xlsx = p
        .web
        .http
        .get(format!("{}/reports/export.xlsx", app.url))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(&xlsx[..2], b"PK");

    // Quitar o pendente atualiza o mesmo compromisso: saldo 4.500, projetado inalterado.
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM transactions WHERE status='planned'")
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    p.web.ok(&format!("/transactions/{id}/settle"), &[]).await;
    let t = totals(&app, &p, today).await;
    assert_eq!((t.realized(), t.projected()), (450_000, 450_000));
    assert_eq!(count(&app, "SELECT count(*) FROM transactions").await, 3);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn card_installments_invoice_and_calendar() {
    let app = spawn().await;
    let p = owner(&app, "Bia").await;
    p.web
        .ok(
            "/cards",
            &[("nickname", "Azul"), ("closing", "10"), ("due", "17")],
        )
        .await;
    assert_eq!(
        p.web
            .post(
                "/cards",
                &[
                    ("nickname", "4111 1111 1111 1111"),
                    ("closing", "1"),
                    ("due", "2")
                ]
            )
            .await
            .status,
        422
    );
    let card: uuid::Uuid = sqlx::query_scalar("SELECT id FROM cards")
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    let card = card.to_string();
    let date = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    add(
        &app,
        &p,
        "expense",
        "lazer",
        "100",
        date,
        "settled",
        &[
            ("payment", "credito"),
            ("card", &card),
            ("installments", "3"),
        ],
    )
    .await;
    let rows: Vec<(i64, NaiveDate, String)> = sqlx::query_as(
        "SELECT amount_cents, due_date, status FROM transactions ORDER BY installment_no",
    )
    .fetch_all(&app.st.db)
    .await
    .unwrap();
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        vec![3334, 3333, 3333]
    );
    // Comprou após o fechamento de dezembro: faturas vencem em janeiro, fevereiro e março do ano seguinte.
    assert_eq!(
        rows.iter().map(|r| dates::iso(r.1)).collect::<Vec<_>>(),
        ["2027-01-17", "2027-02-17", "2027-03-17"]
    );
    assert!(rows.iter().all(|r| r.2 == "planned"));

    let consumption = p
        .web
        .get("/reports?basis=consumption&month=2026-12")
        .await
        .body;
    assert!(
        consumption.contains("R$ 100,00"),
        "compra conta uma vez no consumo"
    );
    assert_eq!(
        totals(&app, &p, date).await.paid,
        0,
        "caixa só conta liquidações"
    );

    let invoice: uuid::Uuid =
        sqlx::query_scalar("SELECT invoice_id FROM transactions WHERE installment_no=1")
            .fetch_one(&app.st.db)
            .await
            .unwrap();
    p.web
        .ok(
            &format!("/invoices/{invoice}/pay"),
            &[("on", &dates::iso(dates::today()))],
        )
        .await;
    assert_eq!(
        p.web
            .post(&format!("/invoices/{invoice}/pay"), &[])
            .await
            .status,
        422,
        "não paga duas vezes"
    );
    assert_eq!(
        count(&app, "SELECT count(*) FROM transactions").await,
        3,
        "pagar fatura não cria despesa"
    );
    assert_eq!(totals(&app, &p, dates::today()).await.paid, 3334);
    assert!(
        p.web
            .get("/reports?basis=consumption&month=2026-12")
            .await
            .body
            .contains("R$ 100,00")
    );
    assert!(p.web.get("/cards").await.body.contains("R$ 33,33"));
    let suggestion = p
        .web
        .get(&format!("/cards/suggest?card={card}&date=2027-02-28"))
        .await
        .body;
    assert!(suggestion.contains("2027-03"), "{suggestion}");

    // Excluir uma parcela exclui a compra inteira e pode ser desfeito.
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM transactions WHERE installment_no=2")
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    // Há parcela paga: sem autorizar o estorno, nada é excluído.
    let delete = format!("/transactions/{id}/delete");
    assert_eq!(p.web.post(&delete, &[]).await.status, 422);
    p.web.ok(&delete, &[("reverse_payment", "yes")]).await;
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM transactions WHERE deleted_at IS NOT NULL"
        )
        .await,
        3
    );
    p.web.ok(&format!("/transactions/{id}/restore"), &[]).await;
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM transactions WHERE deleted_at IS NULL"
        )
        .await,
        3
    );
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn no_income_deficit_benefits_transfers_overdue_and_recurrence() {
    let app = spawn().await;
    let p = owner(&app, "Caio").await;
    let today = dates::today();
    let this = dates::month_start(today);
    let prev = dates::add_months(this, -1);

    add(&app, &p, "expense", "água", "50", today, "settled", &[]).await;
    let page = p.web.get("/dashboard").await.body;
    assert!(
        page.contains("Sem receita no período")
            && page.contains("Sem base de comparação")
            && page.contains("vai faltar dinheiro")
    );

    // Atraso anterior é descontado uma única vez, só no mês corrente.
    add(&app, &p, "expense", "luz", "30", prev, "planned", &[]).await;
    let t = totals(&app, &p, this).await;
    assert_eq!(
        (t.overdue, t.pending_expense, t.projected()),
        (3000, 0, -8000)
    );
    assert_eq!(
        totals(&app, &p, dates::add_months(this, 1)).await.overdue,
        0
    );

    // VR não altera o caixa; transferência não é receita nem despesa.
    let vr = wallet(&app, p.house, "Vale-refeição").await;
    add(
        &app,
        &p,
        "income",
        "outras",
        "500",
        today,
        "settled",
        &[("wallet", &vr)],
    )
    .await;
    add(
        &app,
        &p,
        "expense",
        "refeição",
        "40",
        today,
        "settled",
        &[("payment", "voucher"), ("wallet", &vr)],
    )
    .await;
    let (a, b) = (
        wallet(&app, p.house, "Conta").await,
        wallet(&app, p.house, "Carteira").await,
    );
    p.web
        .ok(
            "/transactions",
            &[
                ("kind", "transfer"),
                ("amount", "200"),
                ("date", &dates::iso(today)),
                ("wallet", &a),
                ("to_wallet", &b),
            ],
        )
        .await;
    let t = totals(&app, &p, this).await;
    assert_eq!((t.received, t.paid, t.realized()), (0, 5000, -5000));
    assert!(
        p.web.get("/dashboard").await.body.contains("R$ 460,00"),
        "saldo do VR"
    );

    // Correção retroativa recalcula a abertura; saldo anterior nunca vira receita.
    add(&app, &p, "income", "salário", "1000", prev, "settled", &[]).await;
    let t = totals(&app, &p, this).await;
    assert_eq!((t.opening, t.received, t.realized()), (100_000, 0, 95_000));
    let id: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM transactions WHERE amount_cents=100000")
            .fetch_one(&app.st.db)
            .await
            .unwrap();
    let cat = category(&app, p.house, "salário").await;
    p.web
        .ok(
            &format!("/transactions/{id}"),
            &[
                ("version", "1"),
                ("description", "Salário"),
                ("amount", "800"),
                ("category", &cat),
                ("date", &dates::iso(prev)),
                ("status", "settled"),
                ("settled_on", &dates::iso(prev)),
                ("wallet", &a),
                ("responsible", "familia"),
            ],
        )
        .await;
    assert_eq!(totals(&app, &p, this).await.opening, 80_000);
    assert_eq!(
        totals(&app, &p, dates::add_months(this, 1)).await.received,
        0
    );
    assert_eq!(count(&app, "SELECT count(*) FROM transactions WHERE kind='income' AND settled_on >= date_trunc('month', now()) AND wallet_id IN (SELECT id FROM wallets WHERE kind='cash')").await, 0);
    // Edição concorrente com versão antiga é recusada.
    let stale = p
        .web
        .post(
            &format!("/transactions/{id}"),
            &[
                ("version", "1"),
                ("description", "x"),
                ("amount", "1"),
                ("category", &cat),
                ("date", &dates::iso(prev)),
                ("status", "settled"),
                ("wallet", &a),
            ],
        )
        .await;
    assert_eq!(stale.status, 422);

    // Recorrência em dia 31: repetir o job não duplica.
    let net = category(&app, p.house, "internet").await;
    p.web
        .ok(
            "/recurrences",
            &[
                ("category", &net),
                ("amount", "99,90"),
                ("day", "31"),
                ("start", &dates::month_key(this)),
                ("payment", "boleto"),
            ],
        )
        .await;
    let first = count(
        &app,
        "SELECT count(*) FROM transactions WHERE recurrence_id IS NOT NULL",
    )
    .await;
    for _ in 0..3 {
        jobs::periodic(&app.st).await.unwrap();
    }
    let after = count(
        &app,
        "SELECT count(*) FROM transactions WHERE recurrence_id IS NOT NULL",
    )
    .await;
    assert_eq!(
        (first, after),
        (1, 2),
        "mês corrente e, pelo job, o seguinte"
    );
    let bad = count(&app, "SELECT count(*) FROM transactions WHERE recurrence_id IS NOT NULL AND ref_date <> (competence + interval '1 month - 1 day')::date").await;
    assert_eq!(bad, 0, "dia inexistente vira o último dia");

    // Alertas: repetir o job não duplica.
    p.web
        .ok(
            "/settings/preferences",
            &[("overdue", "on"), ("deficit", "on"), ("limit", "on")],
        )
        .await;
    let sent = jobs::run_alerts(&app.st, today).await.unwrap();
    assert!(sent >= 1);
    assert_eq!(jobs::run_alerts(&app.st, today).await.unwrap(), 0);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn households_are_isolated_and_roles_enforced() {
    let app = spawn().await;
    let ana = owner(&app, "Ana").await;
    let (beto, beto_id) = register(&app, "Beto").await;
    let invite = ana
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
    beto.ok("/join", &[("code", &token)]).await;
    let (dani, _) = register(&app, "Dani").await;
    assert_eq!(
        dani.post("/join", &[("code", &token)]).await.status,
        422,
        "convite é de uso único"
    );

    // Duas sessões da mesma casa veem a atualização.
    let v1 = beto.get("/live/version").await.body;
    add(
        &app,
        &ana,
        "expense",
        "lazer",
        "12,34",
        dates::today(),
        "settled",
        &[],
    )
    .await;
    assert_ne!(beto.get("/live/version").await.body, v1);
    assert!(beto.get("/transactions").await.body.contains("R$ 12,34"));

    // Envio duplo com a mesma chave grava uma vez.
    let cat = category(&app, ana.house, "lazer").await;
    let idem = uuid::Uuid::new_v4().to_string();
    for _ in 0..2 {
        ana.web
            .ok(
                "/transactions",
                &[
                    ("kind", "expense"),
                    ("category", &cat),
                    ("amount", "5"),
                    ("payment", "pix"),
                    ("idem", &idem),
                ],
            )
            .await;
    }
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM transactions WHERE amount_cents=500"
        )
        .await,
        1
    );

    // Outra casa não lê, não altera e não exporta, mesmo trocando IDs.
    let eva = owner(&app, "Eva").await;
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM transactions WHERE amount_cents=1234")
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    assert_eq!(
        eva.web.get(&format!("/transactions/{id}")).await.status,
        404
    );
    for action in ["delete", "settle", "restore"] {
        assert!(
            eva.web
                .post(&format!("/transactions/{id}/{action}"), &[])
                .await
                .status
                >= 400
        );
    }
    let eva_cat = category(&app, eva.house, "lazer").await;
    let foreign = eva
        .web
        .post(
            "/transactions",
            &[
                ("kind", "expense"),
                ("category", &cat),
                ("amount", "1"),
                ("payment", "pix"),
            ],
        )
        .await;
    assert_eq!(foreign.status, 422, "categoria de outra casa");
    let foreign = eva
        .web
        .post(
            "/transactions",
            &[
                ("kind", "expense"),
                ("category", &eva_cat),
                ("amount", "1"),
                ("payment", "pix"),
                ("responsible", &ana.id.to_string()),
            ],
        )
        .await;
    assert_eq!(foreign.status, 422, "responsável de outra casa");
    assert!(
        eva.web
            .post(
                "/households/select",
                &[("household", &ana.house.to_string())]
            )
            .await
            .status
            == 403
    );
    let export = eva
        .web
        .get(&format!("/reports/export.csv?category={cat}"))
        .await
        .body;
    assert_eq!(export.lines().count(), 1);
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM transactions WHERE deleted_at IS NOT NULL"
        )
        .await,
        0
    );

    // Papéis, último administrador e CSRF.
    assert_eq!(
        beto.post("/settings/invite", &[("role", "admin")])
            .await
            .status,
        403
    );
    assert_eq!(
        ana.web
            .post(
                "/settings/member",
                &[("user", &ana.id.to_string()), ("role", "remove")]
            )
            .await
            .status,
        422
    );
    assert_eq!(
        ana.web
            .post(
                "/settings/member",
                &[("user", &ana.id.to_string()), ("role", "member")]
            )
            .await
            .status,
        422
    );
    let no_csrf = ana
        .web
        .http
        .post(format!("{}/transactions", app.url))
        .form(&[("amount", "1")])
        .send()
        .await
        .unwrap();
    assert_eq!(no_csrf.status(), 403);
    ana.web
        .ok(
            "/settings/member",
            &[("user", &beto_id.to_string()), ("role", "remove")],
        )
        .await;
    assert_eq!(
        beto.get("/dashboard").await.status,
        303,
        "removido perde acesso"
    );

    // Login: destino preservado, sem redirecionamento externo, com limite de tentativas.
    let anon = Browser::new(&app);
    let r = anon.get("/reports?month=2026-12").await;
    assert!(
        r.location.starts_with("/login?next=%2Freports"),
        "{}",
        r.location
    );
    let r = anon
        .ok(
            "/login",
            &[
                ("email", "eva@exemplo.test"),
                ("password", "senha-bem-longa-123"),
                ("next", "//evil.test"),
            ],
        )
        .await;
    assert_eq!(r.location, "/dashboard");
    let brute = Browser::new(&app);
    let mut last = 0;
    for _ in 0..7 {
        last = brute
            .post(
                "/login",
                &[("email", "ana@exemplo.test"), ("password", "errada-errada")],
            )
            .await
            .status;
    }
    assert_eq!(last, 429);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn every_page_renders() {
    let app = spawn_with(|c| c.simulator = true).await;
    let p = owner(&app, "Gil").await;
    for path in [
        "/dashboard",
        "/transactions",
        "/expenses",
        "/income",
        "/transactions/new",
        "/transactions/new?kind=income",
        "/transactions/new?kind=transfer",
        "/transactions?deleted=1",
        "/budget",
        "/cards",
        "/goals",
        "/reports",
        "/settings",
        "/more",
        "/households",
        "/join",
        "/dev/simulator",
        "/static/app.css",
        "/static/app.js",
        "/sw.js",
        "/manifest.webmanifest",
        "/static/offline.html",
        "/health",
    ] {
        assert_eq!(p.web.get(path).await.status, 200, "{path}");
    }
    p.web
        .ok("/goals", &[("name", "Viagem"), ("target", "1000")])
        .await;
    let goal: uuid::Uuid = sqlx::query_scalar("SELECT id FROM goals")
        .fetch_one(&app.st.db)
        .await
        .unwrap();
    p.web
        .ok(&format!("/goals/{goal}/contribute"), &[("amount", "250")])
        .await;
    assert!(p.web.get("/goals").await.body.contains("25,00%"));
    let cat = category(&app, p.house, "lanche").await;
    p.web
        .ok("/budget", &[("category", &cat), ("limit", "10")])
        .await;
    add(
        &app,
        &p,
        "expense",
        "lanche",
        "15",
        dates::today(),
        "settled",
        &[],
    )
    .await;
    assert!(p.web.get("/budget").await.body.contains("ultrapassado"));
    p.web
        .ok(
            "/settings/synonym",
            &[("term", "Coxinha"), ("category", &cat)],
        )
        .await;
    p.web
        .ok(
            "/settings/bands",
            &[
                ("comfort", "50"),
                ("attention", "70"),
                ("alert", "90"),
                ("critical", "100"),
            ],
        )
        .await;
    let conta = wallet(&app, p.house, "Conta").await;
    p.web
        .ok("/settings/wallet", &[("id", &conta), ("opening", "100,00")])
        .await;
    assert!(p.web.get("/dashboard").await.body.contains("R$ 85,00"));
    assert_eq!(p.web.get("/nao-existe").await.status, 404);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn recurrence_future_edit_and_periodic_summaries() {
    let app = spawn().await;
    let p = owner(&app, "Hugo").await;
    let this = dates::month_start(dates::today());
    let net = category(&app, p.house, "internet").await;
    p.web
        .ok(
            "/recurrences",
            &[
                ("category", &net),
                ("amount", "100"),
                ("day", "28"),
                ("start", &dates::month_key(this)),
                ("payment", "boleto"),
            ],
        )
        .await;
    jobs::periodic(&app.st).await.unwrap();
    let id: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM transactions ORDER BY competence LIMIT 1")
            .fetch_one(&app.st.db)
            .await
            .unwrap();
    let date = dates::iso(this.checked_add_days(chrono::Days::new(27)).unwrap());
    let conta = wallet(&app, p.house, "Conta").await;
    p.web
        .ok(
            &format!("/transactions/{id}"),
            &[
                ("version", "1"),
                ("description", "Fibra"),
                ("amount", "120"),
                ("category", &net),
                ("date", &date),
                ("due", &date),
                ("status", "planned"),
                ("payment", "boleto"),
                ("responsible", "familia"),
                ("scope", "future"),
                ("wallet", &conta),
            ],
        )
        .await;
    assert_eq!(
        count(
            &app,
            "SELECT count(*) FROM transactions WHERE amount_cents=12000 AND description='Fibra'"
        )
        .await,
        2
    );

    p.web
        .ok(
            "/settings/preferences",
            &[("weekly", "on"), ("monthly", "on")],
        )
        .await;
    let monday = NaiveDate::from_ymd_opt(2027, 1, 4).unwrap();
    let first = NaiveDate::from_ymd_opt(2027, 2, 1).unwrap(); // também é segunda-feira
    // Sem telefone vinculado o aviso fica na tela, sem envio.
    let before = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(); // outra segunda-feira
    assert_eq!(jobs::run_alerts(&app.st, before).await.unwrap(), 1);
    assert_eq!(count(&app, "SELECT count(*) FROM outbox").await, 0);
    assert!(p.web.get("/settings").await.body.contains("Resumo semanal"));
    sqlx::query("INSERT INTO phone_links (id,household_id,user_id,phone,instance,verified_at) VALUES (gen_random_uuid(),$1,$2,'5511999990000','casa',now())")
        .bind(p.house).bind(p.id).execute(&app.st.db).await.unwrap();
    assert_eq!(jobs::run_alerts(&app.st, monday).await.unwrap(), 1);
    assert_eq!(jobs::run_alerts(&app.st, monday).await.unwrap(), 0);
    assert_eq!(jobs::run_alerts(&app.st, first).await.unwrap(), 2);
    assert_eq!(count(&app, "SELECT count(*) FROM outbox").await, 3);
}
