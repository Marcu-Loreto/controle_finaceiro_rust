//! Hotfix 1.2.1: correção e exclusão de lançamentos e compras no cartão, conferidas no PostgreSQL.
mod common;
use casa_em_dia::{dates, finance, money};
use common::*;
use uuid::Uuid;

struct Ctx {
    app: App,
    p: Person,
    card: String,
    cat: String,
}

async fn card(app: &App, p: &Person, name: &str, closing: &str, due: &str) -> String {
    p.web
        .ok(
            "/cards",
            &[("nickname", name), ("closing", closing), ("due", due)],
        )
        .await;
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM cards WHERE household_id=$1 AND nickname=$2")
        .bind(p.house)
        .bind(name)
        .fetch_one(&app.st.db)
        .await
        .unwrap()
        .to_string()
}

async fn setup(name: &str) -> Ctx {
    let app = spawn().await;
    let p = owner(&app, name).await;
    let card = card(&app, &p, "Azul", "25", "5").await;
    let cat = category(&app, p.house, "supermercado").await;
    Ctx { app, p, card, cat }
}

impl Ctx {
    async fn buy(&self, description: &str, amount: &str, installments: &str) -> Uuid {
        let today = dates::iso(dates::today());
        self.p
            .web
            .ok(
                "/transactions",
                &[
                    ("kind", "expense"),
                    ("description", description),
                    ("amount", amount),
                    ("category", &self.cat),
                    ("date", &today),
                    ("status", "settled"),
                    ("payment", "credito"),
                    ("card", &self.card),
                    ("installments", installments),
                    ("responsible", "familia"),
                ],
            )
            .await;
        sqlx::query_scalar("SELECT id FROM transactions WHERE description=$1 AND deleted_at IS NULL ORDER BY installment_no LIMIT 1")
            .bind(description)
            .fetch_one(&self.app.st.db)
            .await
            .unwrap()
    }

    async fn total(&self) -> i64 {
        count(
            &self.app,
            "SELECT COALESCE(SUM(amount_cents),0)::bigint FROM transactions WHERE deleted_at IS NULL",
        )
        .await
    }

    async fn version(&self, id: Uuid) -> String {
        sqlx::query_scalar::<_, i32>("SELECT version FROM transactions WHERE id=$1")
            .bind(id)
            .fetch_one(&self.app.st.db)
            .await
            .unwrap()
            .to_string()
    }

    /// Envia o formulário de correção de compra no cartão, como a tela envia.
    async fn correct(
        &self,
        by: &Browser,
        id: Uuid,
        total: &str,
        changes: &[(&str, &str)],
    ) -> Reply {
        let today = dates::iso(dates::today());
        let version = self.version(id).await;
        let mut form = vec![
            ("version", version.as_str()),
            ("description", "Farmácia"),
            ("purchase_total", total),
            ("category", self.cat.as_str()),
            ("date", today.as_str()),
            ("card", self.card.as_str()),
            ("installments", "1"),
            ("status", "planned"),
            ("responsible", "familia"),
        ];
        let wallet = wallet(&self.app, self.p.house, "Conta").await;
        form.push(("wallet", &wallet));
        for change in changes {
            form.retain(|f| f.0 != change.0);
            form.push(*change);
        }
        by.post(&format!("/transactions/{id}"), &form).await
    }

    /// (valor, mês da fatura, cartão) das parcelas ativas.
    async fn parcels(&self) -> Vec<(i64, String, String)> {
        sqlx::query_as(
            "SELECT t.amount_cents, to_char(i.competence,'YYYY-MM'), t.card_id::text FROM transactions t
             JOIN invoices i ON i.id=t.invoice_id WHERE t.deleted_at IS NULL ORDER BY t.installment_no",
        )
        .fetch_all(&self.app.st.db)
        .await
        .unwrap()
    }
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn reported_case_edit_or_delete_updates_totals() {
    let c = setup("Ana").await;
    let pharmacy = c.buy("Farmácia", "R$ 12.532,00", "1").await;
    c.buy("Remédio", "R$ 125,32", "1").await;
    assert_eq!(c.total().await, 1_265_732);

    // As ações aparecem na fatura e a confirmação mostra o valor antes de qualquer exclusão.
    let cards = c.p.web.get("/cards").await.body;
    assert!(cards.contains(&format!("/transactions/{pharmacy}?edit=1")));
    assert!(cards.contains(&format!("/transactions/{pharmacy}/delete?from=cards")));
    let ask =
        c.p.web
            .get(&format!("/transactions/{pharmacy}/delete?from=cards"))
            .await;
    assert_eq!(ask.status, 200);
    assert!(
        ask.body
            .contains("Excluir a despesa Farmácia no valor de R$ 12.532,00?"),
        "{}",
        ask.body
    );
    assert!(ask.body.contains("href=\"/cards\">Cancelar"));
    assert_eq!(c.total().await, 1_265_732, "abrir a confirmação não exclui");

    // Cenário A: corrigir o valor.
    let r = c.correct(&c.p.web, pharmacy, "R$ 125,32", &[]).await;
    assert_eq!(r.status, 303, "{}", r.body);
    assert_eq!(c.total().await, 25_064);
    assert!(c.p.web.get("/cards").await.body.contains("R$ 250,64"));
    let month = dates::month_key(dates::today());
    let report =
        c.p.web
            .get(&format!("/reports?basis=consumption&month={month}"))
            .await
            .body;
    assert!(
        report.contains("R$ 250,64") && !report.contains("12.532"),
        "{report}"
    );
    let due: chrono::NaiveDate = sqlx::query_scalar("SELECT due_date FROM invoices LIMIT 1")
        .fetch_one(&c.app.st.db)
        .await
        .unwrap();
    let totals = finance::month_totals(
        &mut c.app.st.db.acquire().await.unwrap(),
        c.p.house,
        due,
        dates::today(),
    )
    .await
    .unwrap();
    assert_eq!(totals.pending_expense, 25_064, "painel do mês da fatura");

    // Cenário B: a correção era um lançamento duplicado, então excluir.
    let old_version = "1";
    assert_eq!(
        c.p.web
            .post(
                &format!("/transactions/{pharmacy}/delete"),
                &[("version", old_version)]
            )
            .await
            .status,
        422,
        "confirmação desatualizada não exclui"
    );
    let version = c.version(pharmacy).await;
    c.p.web
        .ok(
            &format!("/transactions/{pharmacy}/delete"),
            &[("version", &version)],
        )
        .await;
    assert_eq!(c.total().await, money::parse("125,32").unwrap());
    assert_eq!(
        count(&c.app, "SELECT count(*) FROM transactions").await,
        2,
        "lógica"
    );
    assert!(
        count(
            &c.app,
            "SELECT count(*) FROM audit_log WHERE action IN ('alterado','excluído')"
        )
        .await
            >= 2
    );
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn card_purchase_can_move_date_card_and_installments() {
    let c = setup("Bia").await;
    let id = c.buy("Farmácia", "300", "3").await;
    let other = card(&c.app, &c.p, "Verde", "25", "5").await;
    let before = c.parcels().await;
    let first = dates::parse_month(&before[0].1).unwrap();

    // Só a descrição: parcelas intactas, mesmo com o total reenviado.
    let same: &[(&str, &str)] = &[("installments", "3")];
    assert_eq!(c.correct(&c.p.web, id, "300,00", same).await.status, 303);
    assert_eq!(c.parcels().await, before);

    // Data dois meses à frente e outro cartão: mudam as faturas, não o total.
    let later = dates::iso(dates::add_months(dates::today(), 2));
    let r = c
        .correct(
            &c.p.web,
            id,
            "300,00",
            &[
                ("installments", "3"),
                ("date", &later),
                ("card", &other),
                ("first_invoice", &before[0].1),
            ],
        )
        .await;
    assert_eq!(r.status, 303, "{}", r.body);
    let moved = c.parcels().await;
    assert_eq!(c.total().await, 30_000);
    assert!(moved.iter().all(|p| p.2 == other));
    assert_eq!(moved[0].1, dates::month_key(dates::add_months(first, 2)));

    // Mais parcelas e depois menos: soma exata; as removidas não voltam ao desfazer.
    for (n, values) in [("4", vec![2501, 2500, 2500, 2500]), ("2", vec![5001, 5000])] {
        let r = c
            .correct(
                &c.p.web,
                id,
                "100,01",
                &[("installments", n), ("date", &later), ("card", &other)],
            )
            .await;
        assert_eq!(r.status, 303, "{}", r.body);
        assert_eq!(
            c.parcels().await.iter().map(|p| p.0).collect::<Vec<_>>(),
            values
        );
    }
    let removed: Uuid = sqlx::query_scalar(
        "SELECT id FROM transactions WHERE deleted_at IS NOT NULL ORDER BY installment_no LIMIT 1",
    )
    .fetch_one(&c.app.st.db)
    .await
    .unwrap();
    assert_eq!(
        c.p.web
            .post(&format!("/transactions/{removed}/restore"), &[])
            .await
            .status,
        422
    );
    assert!(
        !c.p.web
            .get("/transactions?deleted=1")
            .await
            .body
            .contains("Farmácia")
    );
    c.p.web.ok(&format!("/transactions/{id}/delete"), &[]).await;
    assert_eq!(c.total().await, 0);
    c.p.web
        .ok(&format!("/transactions/{id}/restore"), &[])
        .await;
    assert_eq!(c.total().await, 10_001);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn paid_and_partially_paid_invoices_are_protected() {
    for pay in ["", "50,00"] {
        let c = setup("Caio").await;
        let id = c.buy("Farmácia", "300", "3").await;
        let invoice: Uuid =
            sqlx::query_scalar("SELECT invoice_id FROM transactions WHERE installment_no=1")
                .fetch_one(&c.app.st.db)
                .await
                .unwrap();
        c.p.web
            .ok(&format!("/invoices/{invoice}/pay"), &[("amount", pay)])
            .await;
        let snapshot = "SELECT md5(string_agg(concat_ws('|',id,amount_cents,status,invoice_id,deleted_at),',' ORDER BY id)) FROM transactions";
        let before: String = sqlx::query_scalar(snapshot)
            .fetch_one(&c.app.st.db)
            .await
            .unwrap();
        // Vale também para as parcelas ainda não pagas da mesma compra.
        let second: Uuid = sqlx::query_scalar(
            "SELECT id FROM transactions WHERE installment_no=2 AND split_of IS NULL",
        )
        .fetch_one(&c.app.st.db)
        .await
        .unwrap();
        for target in [id, second] {
            assert_eq!(
                c.p.web
                    .post(&format!("/transactions/{target}/delete"), &[])
                    .await
                    .status,
                422
            );
            let ask = c.p.web.get(&format!("/transactions/{target}/delete")).await;
            assert!(
                ask.body.contains("Autorizo estornar o pagamento"),
                "{}",
                ask.body
            );
            assert_eq!(
                c.correct(&c.p.web, target, "90,00", &[("installments", "3")])
                    .await
                    .status,
                422
            );
        }
        let after: String = sqlx::query_scalar(snapshot)
            .fetch_one(&c.app.st.db)
            .await
            .unwrap();
        assert_eq!(before, after, "{pay:?}");

        // Com autorização expressa, a compra inteira sai; o histórico fica e dá para desfazer.
        c.p.web
            .ok(
                &format!("/transactions/{id}/delete"),
                &[("reverse_payment", "yes")],
            )
            .await;
        assert_eq!(c.total().await, 0);
        c.p.web
            .ok(&format!("/transactions/{id}/restore"), &[])
            .await;
        assert_eq!(c.total().await, 30_000);
    }
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn other_households_and_invalid_values_are_rejected() {
    let c = setup("Duda").await;
    let id = c.buy("Farmácia", "125,32", "1").await;
    let eva = owner(&c.app, "Eva").await;
    assert_eq!(
        eva.web
            .get(&format!("/transactions/{id}/delete"))
            .await
            .status,
        404
    );
    assert_eq!(
        eva.web
            .post(&format!("/transactions/{id}/delete"), &[])
            .await
            .status,
        404
    );
    assert_eq!(c.correct(&eva.web, id, "1,00", &[]).await.status, 404);
    // Cartão de outra casa não pode receber a compra.
    let foreign = card(&c.app, &eva, "Outro", "1", "10").await;
    let r = c
        .correct(&c.p.web, id, "125,32", &[("card", &foreign)])
        .await;
    assert_eq!(r.status, 422);

    for bad in [
        "0",
        "-5",
        "abc",
        "12,345",
        "1,250.90",
        "1000000000,01",
        "99999999999999999999",
    ] {
        assert_eq!(c.correct(&c.p.web, id, bad, &[]).await.status, 422, "{bad}");
    }
    assert_eq!(
        c.correct(&c.p.web, id, "1,00", &[("installments", "200")])
            .await
            .status,
        422
    );
    assert_eq!(c.total().await, 12_532);
    let r =
        c.p.web
            .post(&format!("/transactions/{id}/purge"), &[])
            .await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
#[ignore = "requer banco descartável: bash scripts/test.sh"]
async fn goal_withdrawal_and_negative_opening_balance_work_without_minus_key() {
    let c = setup("Gil").await;
    c.p.web
        .ok("/goals", &[("name", "Viagem"), ("target", "R$ 1.000,00")])
        .await;
    let goal: Uuid = sqlx::query_scalar("SELECT id FROM goals")
        .fetch_one(&c.app.st.db)
        .await
        .unwrap();
    let path = format!("/goals/{goal}/contribute");
    c.p.web.ok(&path, &[("amount", "R$ 125,32")]).await;
    c.p.web
        .ok(&path, &[("amount", "R$ 25,32"), ("op", "withdraw")])
        .await;
    assert_eq!(count(&c.app, "SELECT saved_cents FROM goals").await, 10_000);
    let account = wallet(&c.app, c.p.house, "Conta").await;
    c.p.web
        .ok(
            "/settings/wallet",
            &[
                ("id", &account),
                ("opening", "R$ 125,32"),
                ("negative", "on"),
            ],
        )
        .await;
    assert_eq!(
        count(
            &c.app,
            "SELECT opening_cents FROM wallets WHERE name='Conta'"
        )
        .await,
        -12_532
    );
}
