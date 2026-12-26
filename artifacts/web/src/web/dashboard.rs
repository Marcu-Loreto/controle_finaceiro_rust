use super::*;
use crate::{dates, finance, ledger, money};
use axum::extract::Query;

pub struct Card {
    pub label: &'static str,
    pub value: String,
    pub note: String,
    pub href: String,
}
pub struct Bar {
    pub label: &'static str,
    pub text: String,
    pub band: &'static str,
    pub class: &'static str,
    pub width: u8,
}
pub struct Category {
    pub name: String,
    pub value: String,
    pub width: i64,
    pub href: String,
}
pub struct Column {
    pub label: String,
    pub income: i64,
    pub expense: i64,
    pub title: String,
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardTemplate {
    p: Page,
    month: String,
    month_name: String,
    prev: String,
    next: String,
    projected: String,
    projected_negative: bool,
    cards: Vec<Card>,
    overdue: String,
    pending_income: String,
    bars: Vec<Bar>,
    categories: Vec<Category>,
    evolution: Vec<Column>,
    comparison: String,
    recent: Vec<transactions::Item>,
    benefits: Vec<(String, String)>,
    empty: bool,
}

pub fn selected_month(q: &str) -> chrono::NaiveDate {
    dates::parse_month(q).unwrap_or_else(|| dates::month_start(dates::today()))
}

pub async fn dashboard(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    let today = dates::today();
    let month = selected_month(field(&q, "month"));
    let hid = house.actor.household;
    // Recorrências do mês consultado são geradas sob demanda (idempotente).
    let mut tx = st.db.begin().await?;
    ledger::materialize(&mut tx, hid, month).await?;
    tx.commit().await?;
    let mut c = st.db.acquire().await?;
    let t = finance::month_totals(&mut c, hid, month, today).await?;
    let prev_t = finance::month_totals(&mut c, hid, dates::add_months(month, -1), today).await?;
    let limits: (i32, i32, i32, i32) = sqlx::query_as(
        "SELECT band_comfort,band_attention,band_alert,band_critical FROM households WHERE id=$1",
    )
    .bind(hid)
    .fetch_one(&mut *c)
    .await?;
    let limits = [limits.0, limits.1, limits.2, limits.3];
    let key = dates::month_key(month);
    let bar = |label, (num, den): (i64, i64)| match finance::band(num, den, limits) {
        Some(b) => Bar {
            label,
            text: money::percent(num, den).unwrap_or_default(),
            band: b.label(),
            class: b.class(),
            width: (i128::from(num) * 100 / i128::from(den)).clamp(0, 100) as u8,
        },
        None => Bar {
            label,
            text: format!("Sem receita no período ({} em despesas)", money::brl(num)),
            band: "",
            class: "none",
            width: 0,
        },
    };
    let bars = vec![
        bar("Comprometimento realizado", t.committed()),
        bar("Comprometimento projetado", t.committed_projected()),
    ];
    let link = |extra: &str| format!("/transactions?month={key}&wallet=cash&{extra}");
    let cards = vec![
        Card {
            label: "Receitas recebidas",
            value: money::brl(t.received),
            note: String::new(),
            href: link("kind=income&status=settled"),
        },
        Card {
            label: "Despesas pagas",
            value: money::brl(t.paid),
            note: finance::variation(t.paid, prev_t.paid),
            href: link("kind=expense&status=settled"),
        },
        Card {
            label: "A vencer",
            value: money::brl(t.pending_expense),
            note: "pendentes no mês".into(),
            href: link("kind=expense&status=planned"),
        },
        Card {
            label: "Saldo realizado",
            value: money::brl(t.realized()),
            note: format!("abertura {}", money::brl(t.opening)),
            href: link("status=settled"),
        },
    ];
    let by_cat = finance::paid_by_category(&mut c, hid, month).await?;
    let max = by_cat.first().map_or(1, |x| x.2.max(1));
    let categories = by_cat
        .into_iter()
        .map(|(id, name, v)| Category {
            name,
            value: money::brl(v),
            width: (v * 100 / max).max(2),
            href: link(&format!("kind=expense&status=settled&category={id}")),
        })
        .collect();
    let evo = finance::evolution(&mut c, hid, month).await?;
    let peak = evo.iter().map(|e| e.1.max(e.2)).max().unwrap_or(0).max(1);
    let evolution = evo
        .iter()
        .map(|(m, i, e)| Column {
            label: format!(
                "{}/{}",
                &dates::MONTHS[chrono::Datelike::month0(m) as usize][..3],
                m.format("%y")
            ),
            income: i * 100 / peak,
            expense: e * 100 / peak,
            title: format!(
                "{}: receitas {}, despesas {}",
                dates::month_name(*m),
                money::brl(*i),
                money::brl(*e)
            ),
        })
        .collect();
    let f = ledger::Filter {
        from: Some(month),
        to: Some(dates::month_end(month)),
        limit: 6,
        ..Default::default()
    };
    let rows = ledger::list(&mut c, hid, &f).await?;
    let empty = rows.is_empty() && t == finance::Totals::default();
    let benefits = finance::benefit_balances(&mut c, hid)
        .await?
        .into_iter()
        .map(|(n, v)| (n, money::brl(v)))
        .collect();
    render(DashboardTemplate {
        p: Page::new(&house, &csrf, "Início", "home", field(&q, "ok")),
        month_name: dates::month_name(month),
        prev: dates::month_key(dates::add_months(month, -1)),
        next: dates::month_key(dates::add_months(month, 1)),
        month: key,
        projected: money::brl(t.projected()),
        projected_negative: t.projected() < 0,
        cards,
        overdue: if t.overdue > 0 {
            money::brl(t.overdue)
        } else {
            String::new()
        },
        pending_income: if t.pending_income > 0 {
            money::brl(t.pending_income)
        } else {
            String::new()
        },
        bars,
        categories,
        evolution,
        comparison: finance::variation(t.received, prev_t.received),
        recent: rows.into_iter().map(transactions::Item::from).collect(),
        benefits,
        empty,
    })
}
