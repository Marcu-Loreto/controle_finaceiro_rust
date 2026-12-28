use super::*;
use crate::{dates, ledger, money};
use axum::extract::{Path, Query};
use transactions::{Opt, lookups, options};

pub struct Budget {
    pub name: String,
    pub spent: String,
    pub limit: String,
    pub width: i64,
    pub over: bool,
}
type RecurrenceRow = (
    Uuid,
    String,
    String,
    i64,
    i32,
    chrono::NaiveDate,
    Option<chrono::NaiveDate>,
    bool,
);
pub struct Recurrence {
    pub id: Uuid,
    pub text: String,
    pub active: bool,
}

#[derive(Template)]
#[template(path = "budget.html")]
struct BudgetTemplate {
    p: Page,
    month_name: String,
    month: String,
    budgets: Vec<Budget>,
    categories: Vec<Opt>,
    recurrences: Vec<Recurrence>,
    rec_categories: Vec<Opt>,
    members: Vec<Opt>,
    payments: Vec<Opt>,
    wallets: Vec<Opt>,
    cards: Vec<Opt>,
    this_month: String,
}

pub async fn budget(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    let hid = house.actor.household;
    let month = dashboard::selected_month(field(&q, "month"));
    let l = lookups(&st, hid).await?;
    // Consumo do mês (inclui cartão e VR/VA) contra o limite.
    let rows: Vec<(Uuid, String, i64, i64)> = sqlx::query_as(
        "SELECT c.id, c.name, b.limit_cents, COALESCE(SUM(t.amount_cents),0)::bigint FROM budgets b JOIN categories c ON c.id=b.category_id
         LEFT JOIN transactions t ON t.category_id=b.category_id AND t.household_id=b.household_id AND t.kind='expense' AND t.status<>'cancelled'
           AND t.deleted_at IS NULL AND t.ref_date BETWEEN $2 AND $3
         WHERE b.household_id=$1 GROUP BY c.id, c.name, b.limit_cents ORDER BY c.name",
    )
    .bind(hid)
    .bind(month)
    .bind(dates::month_end(month))
    .fetch_all(&st.db)
    .await?;
    let budgets = rows
        .into_iter()
        .map(|(_, name, limit, spent)| Budget {
            name,
            spent: money::brl(spent),
            limit: money::brl(limit),
            width: (spent.saturating_mul(100) / limit).clamp(0, 100),
            over: spent > limit,
        })
        .collect();
    let recs: Vec<RecurrenceRow> =
        sqlx::query_as("SELECT id,kind,description,amount_cents,day,start_month,end_month,active FROM recurrences WHERE household_id=$1 ORDER BY active DESC, description").bind(hid).fetch_all(&st.db).await?;
    let recurrences = recs
        .into_iter()
        .map(
            |(id, kind, desc, amount, day, start, end, active)| Recurrence {
                id,
                active,
                text: format!(
                    "{} · {desc} · {} · dia {day} · de {}{}{}",
                    if kind == "income" {
                        "Receita"
                    } else {
                        "Despesa"
                    },
                    money::brl(amount),
                    start.format("%m/%Y"),
                    end.map(|e| format!(" até {}", e.format("%m/%Y")))
                        .unwrap_or_default(),
                    if active { "" } else { " · encerrada" }
                ),
            },
        )
        .collect();
    let mut members = vec![("familia".to_string(), "Família".to_string())];
    members.extend(l.members.iter().map(|m| (m.0.to_string(), m.1.clone())));
    render(BudgetTemplate {
        p: Page::new(&house, &csrf, "Orçamento", "more", field(&q, "ok")),
        month_name: dates::month_name(month),
        month: dates::month_key(month),
        budgets,
        categories: options(
            l.categories
                .iter()
                .filter(|c| c.2 == "expense" && !c.3)
                .map(|c| (c.0.to_string(), c.1.clone())),
            "",
        ),
        recurrences,
        rec_categories: options(
            l.categories.iter().filter(|c| !c.3).map(|c| {
                (
                    c.0.to_string(),
                    format!(
                        "{} ({})",
                        c.1,
                        if c.2 == "income" {
                            "receita"
                        } else {
                            "despesa"
                        }
                    ),
                )
            }),
            "",
        ),
        members: options(members, ""),
        payments: options(
            ledger::PAYMENTS
                .iter()
                .map(|p| (p.0.to_string(), p.1.to_string())),
            "boleto",
        ),
        wallets: options(l.wallets.iter().map(|w| (w.0.to_string(), w.1.clone())), ""),
        cards: options(l.cards.iter().map(|c| (c.0.to_string(), c.1.clone())), ""),
        this_month: dates::month_key(dates::today()),
    })
}

/// Valor vazio ou zero remove o limite.
pub async fn set_budget(
    State(st): State<AppState>,
    house: House,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let category =
        uuid_field(&f, "category").ok_or_else(|| AppError::invalid("Escolha a categoria."))?;
    let raw = field(&f, "limit");
    let value = if raw.is_empty() {
        0
    } else {
        money::parse(raw).ok_or_else(|| AppError::invalid("Limite inválido."))?
    };
    let mut tx = st.db.begin().await?;
    if value == 0 {
        sqlx::query("DELETE FROM budgets WHERE household_id=$1 AND category_id=$2")
            .bind(house.actor.household)
            .bind(category)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query("INSERT INTO budgets (household_id,category_id,limit_cents) VALUES ($1,$2,$3) ON CONFLICT (household_id,category_id) DO UPDATE SET limit_cents=$3")
            .bind(house.actor.household)
            .bind(category)
            .bind(value)
            .execute(&mut *tx)
            .await?;
    }
    ledger::audit(
        &mut tx,
        house.actor,
        "budget",
        Some(category),
        "limite alterado",
        serde_json::json!({"limite": value}),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/budget?ok=salvo").into_response())
}

pub async fn create_recurrence(
    State(st): State<AppState>,
    house: House,
    axum::Form(mut f): FormMap,
) -> Result<Response> {
    let category =
        uuid_field(&f, "category").ok_or_else(|| AppError::invalid("Escolha a categoria."))?;
    let kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM categories WHERE household_id=$1 AND id=$2")
            .bind(house.actor.household)
            .bind(category)
            .fetch_optional(&st.db)
            .await?;
    f.insert("kind".into(), kind.ok_or(AppError::NotFound)?);
    f.insert("status".into(), "planned".into());
    let base = transactions::new_tx_from(&f)?;
    let start = dates::parse_month(field(&f, "start"))
        .ok_or_else(|| AppError::invalid("Informe o mês inicial."))?;
    let day = field(&f, "day")
        .parse()
        .map_err(|_| AppError::invalid("Informe o dia."))?;
    let mut tx = st.db.begin().await?;
    ledger::create_recurrence(
        &mut tx,
        house.actor,
        ledger::NewRecurrence {
            base,
            day,
            start,
            end: dates::parse_month(field(&f, "end")),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/budget?ok=salvo").into_response())
}

pub async fn end_recurrence(
    State(st): State<AppState>,
    house: House,
    Path(id): Path<Uuid>,
) -> Result<Response> {
    let mut tx = st.db.begin().await?;
    ledger::end_recurrence(&mut tx, house.actor, id).await?;
    tx.commit().await?;
    Ok(Redirect::to("/budget?ok=salvo").into_response())
}

pub struct Line {
    pub id: Uuid,
    pub description: String,
    pub text: String,
}

pub struct Invoice {
    pub id: Uuid,
    pub title: String,
    pub total: String,
    pub open: bool,
    pub open_cents: i64,
    pub items: Vec<Line>,
}
pub struct CardView {
    pub id: Uuid,
    pub name: String,
    pub days: String,
    pub invoices: Vec<Invoice>,
}

#[derive(Template)]
#[template(path = "cards.html")]
struct CardsTemplate {
    p: Page,
    cards: Vec<CardView>,
    today: String,
    wallets: Vec<Opt>,
}

pub async fn cards(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    let hid = house.actor.household;
    let list: Vec<(Uuid, String, i32, i32)> = sqlx::query_as("SELECT id,nickname,closing_day,due_day FROM cards WHERE household_id=$1 AND NOT archived ORDER BY nickname").bind(hid).fetch_all(&st.db).await?;
    let mut conn = st.db.acquire().await?;
    let mut views = Vec::new();
    for (id, name, closing, due) in list {
        let rows = ledger::list(
            &mut conn,
            hid,
            &ledger::Filter {
                card: Some(id),
                limit: 500,
                ..Default::default()
            },
        )
        .await?;
        let invoices: Vec<(Uuid, chrono::NaiveDate, chrono::NaiveDate, Option<chrono::NaiveDate>)> =
            sqlx::query_as("SELECT id,closing_date,due_date,paid_on FROM invoices WHERE household_id=$1 AND card_id=$2 ORDER BY due_date DESC LIMIT 24").bind(hid).bind(id).fetch_all(&mut *conn).await?;
        let invoices = invoices
            .into_iter()
            .rev()
            .filter_map(|(inv, close, due, paid)| {
                let items: Vec<&ledger::Tx> = rows
                    .iter()
                    .filter(|r| r.invoice_id == Some(inv) && r.status != "cancelled")
                    .collect();
                if items.is_empty() {
                    return None;
                }
                let open: i64 = items
                    .iter()
                    .filter(|r| r.status == "planned")
                    .map(|r| r.amount_cents)
                    .sum();
                Some(Invoice {
                    id: inv,
                    title: format!(
                        "Vence {} · fecha {}{}",
                        dates::br(due),
                        dates::br(close),
                        paid.filter(|_| open == 0)
                            .map(|p| format!(" · paga em {}", dates::br(p)))
                            .unwrap_or_default()
                    ),
                    total: money::brl(if open > 0 {
                        open
                    } else {
                        items.iter().map(|r| r.amount_cents).sum()
                    }),
                    open: open > 0,
                    open_cents: open,
                    items: items
                        .iter()
                        .map(|r| Line {
                            id: r.id,
                            description: r.description.clone(),
                            text: format!(
                                "{} · {} · {}/{} · {}",
                                dates::br(r.ref_date),
                                r.description,
                                r.installment_no.unwrap_or(1),
                                r.installment_count.unwrap_or(1),
                                money::brl(r.amount_cents)
                            ),
                        })
                        .collect(),
                })
            })
            .collect();
        views.push(CardView {
            id,
            name,
            days: format!("fecha dia {closing}, vence dia {due}"),
            invoices,
        });
    }
    let l = lookups(&st, hid).await?;
    render(CardsTemplate {
        p: Page::new(&house, &csrf, "Cartões", "more", field(&q, "ok")),
        cards: views,
        today: dates::iso(dates::today()),
        wallets: options(
            l.wallets
                .iter()
                .filter(|w| w.2 == "cash")
                .map(|w| (w.0.to_string(), w.1.clone())),
            "",
        ),
    })
}

pub async fn create_card(
    State(st): State<AppState>,
    house: House,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let name = field(&f, "nickname");
    // Nunca aceitar número de cartão ou código de segurança.
    if name.is_empty()
        || name.chars().count() > 30
        || name.chars().filter(char::is_ascii_digit).count() > 4
    {
        return Err(AppError::invalid(
            "Use apenas um apelido (nunca o número do cartão).",
        ));
    }
    let day = |k| {
        field(&f, k)
            .parse::<i32>()
            .ok()
            .filter(|d| (1..=31).contains(d))
            .ok_or_else(|| AppError::invalid("Dia inválido."))
    };
    let mut tx = st.db.begin().await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO cards (id,household_id,nickname,closing_day,due_day) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(id)
    .bind(house.actor.household)
    .bind(name)
    .bind(day("closing")?)
    .bind(day("due")?)
    .execute(&mut *tx)
    .await?;
    ledger::audit(
        &mut tx,
        house.actor,
        "card",
        Some(id),
        "cartão criado",
        serde_json::json!({"apelido": name}),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/cards?ok=salvo").into_response())
}

pub async fn archive_card(
    State(st): State<AppState>,
    house: House,
    Path(id): Path<Uuid>,
) -> Result<Response> {
    let mut tx = st.db.begin().await?;
    let r = sqlx::query("UPDATE cards SET archived=true WHERE household_id=$1 AND id=$2")
        .bind(house.actor.household)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    ledger::audit(
        &mut tx,
        house.actor,
        "card",
        Some(id),
        "cartão arquivado",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/cards?ok=salvo").into_response())
}

pub async fn suggest(
    State(st): State<AppState>,
    house: House,
    Query(q): QueryMap,
) -> Result<Response> {
    let card = uuid_field(&q, "card").ok_or(AppError::NotFound)?;
    let date = dates::parse_date(field(&q, "date")).unwrap_or_else(dates::today);
    let due = ledger::suggest_due(
        &mut *st.db.acquire().await?,
        house.actor.household,
        card,
        date,
    )
    .await?;
    Ok(Json(serde_json::json!({"month": dates::month_key(due), "label": format!("vence em {}", dates::br(due))})).into_response())
}

pub async fn pay_invoice(
    State(st): State<AppState>,
    house: House,
    Path(id): Path<Uuid>,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let on = dates::parse_date(field(&f, "on")).unwrap_or_else(dates::today);
    let amount = match field(&f, "amount") {
        "" => None,
        v => Some(money::parse(v).ok_or_else(|| AppError::invalid("Valor inválido."))?),
    };
    let mut tx = st.db.begin().await?;
    ledger::pay_invoice(
        &mut tx,
        house.actor,
        id,
        on,
        amount,
        field(&f, "open").parse().ok(),
        uuid_field(&f, "wallet"),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/cards?ok=pago").into_response())
}

pub struct Goal {
    pub id: Uuid,
    pub name: String,
    pub text: String,
    pub width: i64,
}

#[derive(Template)]
#[template(path = "goals.html")]
struct GoalsTemplate {
    p: Page,
    goals: Vec<Goal>,
}

pub async fn goals(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    let rows: Vec<(Uuid, String, i64, i64, Option<chrono::NaiveDate>)> =
        sqlx::query_as("SELECT id,name,target_cents,saved_cents,deadline FROM goals WHERE household_id=$1 ORDER BY deadline NULLS LAST, name").bind(house.actor.household).fetch_all(&st.db).await?;
    let goals = rows
        .into_iter()
        .map(|(id, name, target, saved, deadline)| Goal {
            id,
            name,
            width: (saved.saturating_mul(100) / target).min(100),
            text: format!(
                "{} de {} · {}{}",
                money::brl(saved),
                money::brl(target),
                money::percent(saved, target).unwrap_or_default(),
                deadline
                    .map(|d| format!(" · até {}", dates::br(d)))
                    .unwrap_or_default()
            ),
        })
        .collect();
    render(GoalsTemplate {
        p: Page::new(&house, &csrf, "Metas", "more", field(&q, "ok")),
        goals,
    })
}

pub async fn create_goal(
    State(st): State<AppState>,
    house: House,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let name = field(&f, "name");
    let target = money::parse(field(&f, "target"))
        .filter(|v| *v > 0)
        .ok_or_else(|| AppError::invalid("Informe o valor da meta."))?;
    if name.is_empty() || name.len() > 80 {
        return Err(AppError::invalid("Dê um nome à meta."));
    }
    let mut tx = st.db.begin().await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO goals (id,household_id,name,target_cents,deadline) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(id)
    .bind(house.actor.household)
    .bind(name)
    .bind(target)
    .bind(dates::parse_date(field(&f, "deadline")))
    .execute(&mut *tx)
    .await?;
    ledger::audit(
        &mut tx,
        house.actor,
        "goal",
        Some(id),
        "meta criada",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/goals?ok=salvo").into_response())
}

/// O progresso da meta é um controle próprio: não altera o caixa.
pub async fn goal_action(
    State(st): State<AppState>,
    house: House,
    Path((id, action)): Path<(Uuid, String)>,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let hid = house.actor.household;
    let mut tx = st.db.begin().await?;
    let affected = match action.as_str() {
        "contribute" => {
            let raw = field(&f, "amount");
            let (negative, raw) = raw.strip_prefix('-').map_or((false, raw), |r| (true, r));
            let value = money::parse(raw).ok_or_else(|| AppError::invalid("Valor inválido."))?;
            let negative = negative || field(&f, "op") == "withdraw";
            sqlx::query("UPDATE goals SET saved_cents = GREATEST(saved_cents + $3, 0) WHERE household_id=$1 AND id=$2")
                .bind(hid)
                .bind(id)
                .bind(if negative { -value } else { value })
                .execute(&mut *tx)
                .await?
        }
        "delete" => {
            sqlx::query("DELETE FROM goals WHERE household_id=$1 AND id=$2")
                .bind(hid)
                .bind(id)
                .execute(&mut *tx)
                .await?
        }
        _ => return Err(AppError::NotFound),
    };
    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    ledger::audit(
        &mut tx,
        house.actor,
        "goal",
        Some(id),
        &action,
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/goals?ok=salvo").into_response())
}
