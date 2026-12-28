use super::*;
use crate::{
    dates,
    ledger::{self, Filter, NewTx, Tx},
    money,
};
use axum::extract::{Path, Query};
use chrono::NaiveDate;

pub struct Item {
    pub id: Uuid,
    pub date: String,
    pub description: String,
    pub meta: String,
    pub amount: String,
    pub kind: String,
    pub status: &'static str,
    pub deleted: bool,
}

pub fn status_label(t: &Tx) -> &'static str {
    match (t.status.as_str(), t.kind.as_str()) {
        ("cancelled", _) => "cancelado",
        ("settled", "income") => "recebido",
        ("settled", "transfer") => "transferido",
        ("settled", _) => "pago",
        _ if t.due_date.is_some_and(|d| d < dates::today()) => "atrasado",
        _ => "previsto",
    }
}

impl From<Tx> for Item {
    fn from(t: Tx) -> Self {
        let mut meta = vec![t.category.clone().unwrap_or_else(|| "transferência".into())];
        if let Some(p) = &t.payment_method {
            meta.push(ledger::payment_label(p).into());
        }
        if let (Some(n), Some(c)) = (t.installment_no, t.installment_count) {
            meta.push(format!("parcela {n}/{c}"));
        }
        if t.wallet_kind != "cash" {
            meta.push(t.wallet.clone());
        }
        meta.push(format!(
            "resp. {}",
            t.responsible.as_deref().unwrap_or("Família")
        ));
        meta.push(format!("por {}", t.author));
        meta.push(
            match t.channel.as_str() {
                "whatsapp" => "via WhatsApp",
                "web" => "via web",
                _ => "automático",
            }
            .into(),
        );
        if t.split_of.is_some() {
            meta.push("pagamento parcial".into());
        } else if t.has_parts {
            meta.push("saldo restante".into());
        }
        Item {
            id: t.id,
            date: dates::br(t.settled_on.or(t.due_date).unwrap_or(t.ref_date)),
            status: status_label(&t),
            description: t.description,
            meta: meta.join(" · "),
            amount: money::brl(if t.kind == "expense" {
                -t.amount_cents
            } else {
                t.amount_cents
            }),
            kind: t.kind,
            deleted: t.deleted,
        }
    }
}

pub struct Opt {
    pub value: String,
    pub label: String,
    pub selected: bool,
}
pub fn options(list: impl IntoIterator<Item = (String, String)>, selected: &str) -> Vec<Opt> {
    list.into_iter()
        .map(|(value, label)| Opt {
            selected: value == selected,
            value,
            label,
        })
        .collect()
}

/// Listas usadas pelos formulários e filtros.
pub struct Lookups {
    pub categories: Vec<(Uuid, String, String, bool)>,
    pub members: Vec<(Uuid, String)>,
    pub wallets: Vec<(Uuid, String, String)>,
    pub cards: Vec<(Uuid, String)>,
}

pub async fn lookups(st: &AppState, hid: Uuid) -> Result<Lookups> {
    let categories = sqlx::query_as("SELECT id,name,kind,archived FROM categories WHERE household_id=$1 ORDER BY (name IN ('outros','outras')), name").bind(hid).fetch_all(&st.db).await?;
    let members = sqlx::query_as("SELECT u.id,u.name FROM members m JOIN users u ON u.id=m.user_id WHERE m.household_id=$1 AND m.active ORDER BY u.name").bind(hid).fetch_all(&st.db).await?;
    let wallets = sqlx::query_as("SELECT id,name,kind FROM wallets WHERE household_id=$1 ORDER BY kind, (name='Conta') DESC, name").bind(hid).fetch_all(&st.db).await?;
    let cards = sqlx::query_as(
        "SELECT id,nickname FROM cards WHERE household_id=$1 AND NOT archived ORDER BY nickname",
    )
    .bind(hid)
    .fetch_all(&st.db)
    .await?;
    Ok(Lookups {
        categories,
        members,
        wallets,
        cards,
    })
}

/// Converte parâmetros da URL em filtro; usado por extrato, relatórios e exportações.
pub fn filter_from(q: &HashMap<String, String>) -> Filter {
    let opt = |k: &str| Some(field(q, k).to_string()).filter(|s| !s.is_empty());
    let month = dates::parse_month(field(q, "month"));
    let (mut from, mut to) = (
        dates::parse_date(field(q, "from")),
        dates::parse_date(field(q, "to")),
    );
    if from.is_none() && to.is_none() {
        from = month;
        to = month.map(dates::month_end);
    }
    let member = match field(q, "member") {
        "familia" => Some(None),
        v => Uuid::parse_str(v).ok().map(Some),
    };
    Filter {
        from,
        to,
        consumption: field(q, "basis") == "consumption",
        kind: opt("kind"),
        category: uuid_field(q, "category"),
        member,
        payment: opt("payment"),
        channel: opt("channel"),
        status: opt("status"),
        wallet_class: opt("wallet").filter(|w| w == "cash" || w == "benefit"),
        card: uuid_field(q, "card"),
        deleted: field(q, "deleted") == "1",
        limit: 0,
    }
}

pub struct FilterForm {
    pub month: String,
    pub from: String,
    pub to: String,
    pub categories: Vec<Opt>,
    pub members: Vec<Opt>,
    pub payments: Vec<Opt>,
    pub channels: Vec<Opt>,
    pub statuses: Vec<Opt>,
    pub kinds: Vec<Opt>,
    pub bases: Vec<Opt>,
    pub wallets: Vec<Opt>,
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

pub fn filter_form(l: &Lookups, q: &HashMap<String, String>) -> FilterForm {
    let mut members = vec![("familia".to_string(), "Família".to_string())];
    members.extend(l.members.iter().map(|m| (m.0.to_string(), m.1.clone())));
    FilterForm {
        month: field(q, "month").into(),
        from: field(q, "from").into(),
        to: field(q, "to").into(),
        categories: options(
            l.categories.iter().map(|c| {
                (
                    c.0.to_string(),
                    format!("{}{}", c.1, if c.3 { " (arquivada)" } else { "" }),
                )
            }),
            field(q, "category"),
        ),
        members: options(members, field(q, "member")),
        payments: options(pairs(&ledger::PAYMENTS), field(q, "payment")),
        channels: options(
            pairs(&[
                ("web", "Web"),
                ("whatsapp", "WhatsApp"),
                ("system", "Recorrência"),
            ]),
            field(q, "channel"),
        ),
        statuses: options(
            pairs(&[
                ("settled", "Realizado"),
                ("planned", "Previsto"),
                ("cancelled", "Cancelado"),
            ]),
            field(q, "status"),
        ),
        kinds: options(
            pairs(&[
                ("expense", "Despesas"),
                ("income", "Receitas"),
                ("transfer", "Transferências"),
            ]),
            field(q, "kind"),
        ),
        bases: options(
            pairs(&[
                ("cash", "Caixa (liquidação/vencimento)"),
                ("consumption", "Consumo (data da compra)"),
            ]),
            field(q, "basis"),
        ),
        wallets: options(
            pairs(&[("cash", "Dinheiro"), ("benefit", "VR/VA")]),
            field(q, "wallet"),
        ),
    }
}

#[derive(Template)]
#[template(path = "transactions.html")]
struct ListTemplate {
    p: Page,
    f: FilterForm,
    items: Vec<Item>,
    total_income: String,
    total_expense: String,
    base_path: &'static str,
    trash: bool,
}

async fn list(
    st: AppState,
    house: House,
    csrf: Csrf,
    mut q: HashMap<String, String>,
    path: &'static str,
    title: &'static str,
    kind: Option<&str>,
) -> Result<Response> {
    if let Some(k) = kind {
        q.insert("kind".into(), k.into());
    }
    if !q.contains_key("month")
        && !q.contains_key("from")
        && !q.contains_key("status")
        && field(&q, "deleted") != "1"
    {
        q.insert("month".into(), dates::month_key(dates::today()));
    }
    let l = lookups(&st, house.actor.household).await?;
    let filter = filter_from(&q);
    let rows = ledger::list(&mut *st.db.acquire().await?, house.actor.household, &filter).await?;
    let sum = |k: &str| {
        money::brl(
            rows.iter()
                .filter(|r| r.kind == k && r.status != "cancelled")
                .map(|r| r.amount_cents)
                .sum(),
        )
    };
    render(ListTemplate {
        total_income: sum("income"),
        total_expense: sum("expense"),
        f: filter_form(&l, &q),
        p: Page::new(&house, &csrf, title, "list", field(&q, "ok")),
        items: rows.into_iter().map(Item::from).collect(),
        base_path: path,
        trash: filter.deleted,
    })
}

pub async fn list_all(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    list(st, house, csrf, q, "/transactions", "Lançamentos", None).await
}
pub async fn list_expenses(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    list(st, house, csrf, q, "/expenses", "Despesas", Some("expense")).await
}
pub async fn list_income(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    list(st, house, csrf, q, "/income", "Receitas", Some("income")).await
}

#[derive(Template)]
#[template(path = "form.html")]
struct FormTemplate {
    p: Page,
    kind: String,
    error: String,
    idem: String,
    amount: String,
    description: String,
    date: String,
    due: String,
    note: String,
    planned: bool,
    installments: String,
    first_invoice: String,
    categories: Vec<Opt>,
    shortcuts: Vec<(Uuid, String)>,
    members: Vec<Opt>,
    payments: Vec<Opt>,
    wallets: Vec<Opt>,
    cards: Vec<Opt>,
    to_wallets: Vec<Opt>,
}

async fn form(
    st: &AppState,
    house: &House,
    csrf: &Csrf,
    v: &HashMap<String, String>,
    error: String,
) -> Result<Response> {
    let l = lookups(st, house.actor.household).await?;
    let kind = match field(v, "kind") {
        "income" => "income",
        "transfer" => "transfer",
        _ => "expense",
    };
    let cats: Vec<_> = l
        .categories
        .iter()
        .filter(|c| c.2 == kind && !c.3)
        .collect();
    let mut members = vec![("familia".to_string(), "Família".to_string())];
    members.extend(l.members.iter().map(|m| (m.0.to_string(), m.1.clone())));
    let me = house.actor.user.to_string();
    let responsible = if v.contains_key("responsible") {
        field(v, "responsible")
    } else {
        &me
    };
    let payment = if v.contains_key("payment") {
        field(v, "payment")
    } else {
        "pix"
    };
    let wallets = || l.wallets.iter().map(|w| (w.0.to_string(), w.1.clone()));
    let today = dates::iso(dates::today());
    let or = |k: &str, d: &str| {
        Some(field(v, k))
            .filter(|s| !s.is_empty())
            .unwrap_or(d)
            .to_string()
    };
    let status = if error.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    let page = render(FormTemplate {
        p: Page::new(
            house,
            csrf,
            match kind {
                "income" => "Nova receita",
                "transfer" => "Transferência",
                _ => "Nova despesa",
            },
            "new",
            "",
        ),
        kind: kind.into(),
        error,
        idem: or("idem", &Uuid::new_v4().to_string()),
        amount: field(v, "amount").into(),
        description: field(v, "description").into(),
        date: or("date", &today),
        due: field(v, "due").into(),
        note: field(v, "note").into(),
        planned: field(v, "status") == "planned",
        installments: or("installments", "1"),
        first_invoice: field(v, "first_invoice").into(),
        categories: options(
            cats.iter().map(|c| (c.0.to_string(), c.1.clone())),
            field(v, "category"),
        ),
        shortcuts: cats
            .iter()
            .filter(|c| {
                [
                    "supermercado",
                    "gasolina",
                    "lanche",
                    "refeição",
                    "luz",
                    "salário",
                    "serviços",
                ]
                .contains(&c.1.as_str())
            })
            .map(|c| (c.0, c.1.clone()))
            .collect(),
        members: options(members, responsible),
        payments: options(pairs(&ledger::PAYMENTS), payment),
        wallets: options(wallets(), field(v, "wallet")),
        cards: options(
            l.cards.iter().map(|c| (c.0.to_string(), c.1.clone())),
            field(v, "card"),
        ),
        to_wallets: options(wallets(), field(v, "to_wallet")),
    })?;
    Ok((status, page).into_response())
}

pub async fn new_page(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(mut q): QueryMap,
) -> Result<Response> {
    q.remove("idem");
    form(&st, &house, &csrf, &q, String::new()).await
}

pub fn responsible_from(v: &HashMap<String, String>) -> Option<Uuid> {
    uuid_field(v, "responsible")
}

fn date_field(v: &HashMap<String, String>, k: &str) -> Result<Option<NaiveDate>> {
    match field(v, k) {
        "" => Ok(None),
        s => dates::parse_date(s)
            .map(Some)
            .ok_or_else(|| AppError::invalid("Data inválida.")),
    }
}

pub fn new_tx_from(v: &HashMap<String, String>) -> Result<NewTx> {
    let kind = field(v, "kind").to_string();
    let date = date_field(v, "date")?.unwrap_or_else(dates::today);
    let planned = field(v, "status") == "planned";
    let due = date_field(v, "due")?.or(planned.then_some(date));
    let opt = |k: &str| Some(field(v, k).to_string()).filter(|s| !s.is_empty());
    let payment = if kind == "expense" {
        opt("payment")
    } else {
        None
    };
    Ok(NewTx {
        amount: money::parse(field(v, "amount"))
            .ok_or_else(|| AppError::invalid("Informe o valor como 250 ou 1.250,90."))?,
        description: field(v, "description").into(),
        category: uuid_field(v, "category"),
        responsible: responsible_from(v),
        date,
        due,
        settled_on: (!planned).then_some(date),
        // Voucher usa a carteira de benefício; demais formas usam dinheiro.
        wallet: uuid_field(v, "wallet"),
        to_wallet: (kind == "transfer")
            .then(|| uuid_field(v, "to_wallet"))
            .flatten(),
        card: uuid_field(v, "card"),
        installments: field(v, "installments").parse().unwrap_or(1),
        first_invoice: dates::parse_month(field(v, "first_invoice")),
        note: field(v, "note").into(),
        channel: "web".into(),
        origin_key: uuid_field(v, "idem").map(|u| format!("web:{u}")),
        payment,
        kind,
    })
}

/// Reenvio idêntico é ignorado pelo livro-caixa. Se o formulário já gravado voltar com outros
/// dados (botão voltar, rede instável), avisa em vez de responder "salvo" sem gravar.
async fn ensure_same_submission(
    conn: &mut sqlx::PgConnection,
    household: Uuid,
    n: &NewTx,
) -> Result<()> {
    let Some(key) = &n.origin_key else {
        return Ok(());
    };
    let (count, same): (i64, Option<bool>) = sqlx::query_as(
        "SELECT count(*), bool_and(kind=$3 AND category_id IS NOT DISTINCT FROM $4 AND note=$5)
                AND sum(amount_cents)=$6
         FROM transactions WHERE household_id=$1 AND (origin_key=$2 OR starts_with(origin_key, $2||'#'))",
    )
    .bind(household)
    .bind(key)
    .bind(&n.kind)
    .bind(n.category)
    .bind(&n.note)
    .bind(n.amount)
    .fetch_one(conn)
    .await?;
    if count > 0 && same != Some(true) {
        return Err(AppError::invalid(
            "Este formulário já tinha sido salvo com outros dados. Confira em Lançamentos; para registrar outro, abra um novo lançamento.",
        ));
    }
    Ok(())
}

pub async fn create(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    axum::Form(v): FormMap,
) -> Result<Response> {
    let result: Result<()> = async {
        let new = new_tx_from(&v)?;
        let mut tx = st.db.begin().await?;
        ensure_same_submission(&mut tx, house.actor.household, &new).await?;
        ledger::create(&mut tx, house.actor, new).await?;
        tx.commit().await?;
        Ok(())
    }
    .await;
    match result {
        Ok(()) => Ok(Redirect::to("/transactions?ok=salvo").into_response()),
        Err(AppError::Invalid(m)) => form(&st, &house, &csrf, &v, m).await,
        Err(e) => Err(e),
    }
}

pub struct History {
    pub at: String,
    pub who: String,
    pub action: String,
}

#[derive(Template)]
#[template(path = "transaction.html")]
struct ShowTemplate {
    p: Page,
    t: Tx,
    item: Item,
    amount: String,
    date: String,
    due: String,
    settled: String,
    today: String,
    categories: Vec<Opt>,
    members: Vec<Opt>,
    payments: Vec<Opt>,
    wallets: Vec<Opt>,
    statuses: Vec<Opt>,
    history: Vec<History>,
    /// Compra no cartão que ainda pode ter valor, data, cartão e parcelas corrigidos.
    purchase: Option<PurchaseForm>,
    paid_card: bool,
    editing: bool,
}

pub struct PurchaseForm {
    pub total: String,
    pub installments: i32,
    pub first_invoice: String,
    pub cards: Vec<Opt>,
}

/// Parcelas ativas da compra: total em centavos, quantidade, primeiro vencimento e cartão.
async fn purchase_summary(
    conn: &mut sqlx::PgConnection,
    hid: Uuid,
    purchase: Uuid,
) -> Result<(i64, i64, Option<NaiveDate>, Option<Uuid>)> {
    Ok(sqlx::query_as(
        "SELECT COALESCE(SUM(amount_cents),0)::bigint, count(*), min(due_date), (array_agg(card_id))[1]
         FROM transactions WHERE household_id=$1 AND purchase_id=$2 AND deleted_at IS NULL",
    )
    .bind(hid)
    .bind(purchase)
    .fetch_one(conn)
    .await?)
}

pub async fn show(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Path(id): Path<Uuid>,
    Query(q): QueryMap,
) -> Result<Response> {
    let hid = house.actor.household;
    let t = ledger::get(&mut *st.db.acquire().await?, hid, id).await?;
    let l = lookups(&st, hid).await?;
    let mut members = vec![("familia".to_string(), "Família".to_string())];
    members.extend(l.members.iter().map(|m| (m.0.to_string(), m.1.clone())));
    let rows: Vec<(chrono::DateTime<chrono::Utc>, String, String)> = sqlx::query_as(
        "SELECT a.at, u.name, a.action FROM audit_log a JOIN users u ON u.id=a.user_id WHERE a.household_id=$1 AND a.entity_id=$2 ORDER BY a.at DESC LIMIT 30",
    )
    .bind(hid)
    .bind(id)
    .fetch_all(&st.db)
    .await?;
    let history = rows
        .into_iter()
        .map(|(at, who, action)| History {
            at: at
                .with_timezone(&chrono_tz::America::Sao_Paulo)
                .format("%d/%m/%Y %H:%M")
                .to_string(),
            who,
            action,
        })
        .collect();
    let mut conn = st.db.acquire().await?;
    let paid_card = ledger::card_payment_exists(&mut conn, hid, &t).await?;
    let purchase = match t.purchase_id.filter(|_| !paid_card && !t.deleted) {
        Some(id) => {
            let (total, count, first, card) = purchase_summary(&mut conn, hid, id).await?;
            let mut cards: Vec<(String, String)> = l
                .cards
                .iter()
                .map(|c| (c.0.to_string(), c.1.clone()))
                .collect();
            let current = card.map(|c| c.to_string()).unwrap_or_default();
            if !cards.iter().any(|c| c.0 == current) {
                let name = t.card.clone().unwrap_or_default();
                cards.push((current.clone(), format!("{name} (arquivado)")));
            }
            Some(PurchaseForm {
                total: money::input(total),
                installments: count as i32,
                first_invoice: first.map(dates::month_key).unwrap_or_default(),
                cards: options(cards, &current),
            })
        }
        None => None,
    };
    render(ShowTemplate {
        purchase,
        paid_card,
        editing: field(&q, "edit") == "1",
        p: Page::new(&house, &csrf, "Lançamento", "list", field(&q, "ok")),
        amount: money::input(t.amount_cents),
        date: dates::iso(t.ref_date),
        due: t.due_date.map(dates::iso).unwrap_or_default(),
        settled: t.settled_on.map(dates::iso).unwrap_or_default(),
        today: dates::iso(dates::today()),
        categories: options(
            l.categories
                .iter()
                .filter(|c| c.2 == t.kind && (!c.3 || Some(c.0) == t.category_id))
                .map(|c| (c.0.to_string(), c.1.clone())),
            &t.category_id.map(|c| c.to_string()).unwrap_or_default(),
        ),
        members: options(
            members,
            &t.responsible_id
                .map_or("familia".to_string(), |c| c.to_string()),
        ),
        payments: options(
            pairs(&ledger::PAYMENTS),
            t.payment_method.as_deref().unwrap_or(""),
        ),
        wallets: options(
            l.wallets.iter().map(|w| (w.0.to_string(), w.1.clone())),
            &t.wallet_id.to_string(),
        ),
        statuses: options(
            pairs(&[
                ("planned", "Previsto"),
                ("settled", "Realizado"),
                ("cancelled", "Cancelado"),
            ]),
            &t.status,
        ),
        item: Item::from(t.clone()),
        t,
        history,
    })
}

pub async fn update(
    State(st): State<AppState>,
    house: House,
    Path(id): Path<Uuid>,
    axum::Form(v): FormMap,
) -> Result<Response> {
    let date = date_field(&v, "date")?.ok_or_else(|| AppError::invalid("Informe a data."))?;
    // Só o formulário de compra no cartão envia o total; `amount` é sempre o valor da própria linha.
    let purchase = match field(&v, "purchase_total") {
        "" => None,
        total => Some(ledger::PurchaseEdit {
            total: money::parse(total).ok_or_else(|| AppError::invalid("Valor inválido."))?,
            date,
            card: uuid_field(&v, "card").ok_or_else(|| AppError::invalid("Escolha o cartão."))?,
            installments: field(&v, "installments")
                .parse()
                .map_err(|_| AppError::invalid("Quantidade de parcelas inválida."))?,
            first_invoice: dates::parse_month(field(&v, "first_invoice")),
        }),
    };
    let mut tx = st.db.begin().await?;
    let old = ledger::get(&mut tx, house.actor.household, id).await?;
    let amount = match &purchase {
        Some(_) => old.amount_cents,
        None => {
            money::parse(field(&v, "amount")).ok_or_else(|| AppError::invalid("Valor inválido."))?
        }
    };
    let edit = ledger::Edit {
        description: field(&v, "description").into(),
        amount,
        category: uuid_field(&v, "category"),
        responsible: responsible_from(&v),
        date,
        due: date_field(&v, "due")?,
        status: field(&v, "status").into(),
        settled_on: date_field(&v, "settled_on")?,
        payment: Some(field(&v, "payment").to_string()).filter(|s| !s.is_empty()),
        wallet: uuid_field(&v, "wallet").ok_or_else(|| AppError::invalid("Escolha a carteira."))?,
        note: field(&v, "note").into(),
        version: field(&v, "version").parse().unwrap_or(0),
        future: field(&v, "scope") == "future",
        purchase,
    };
    ledger::update(&mut tx, house.actor, id, edit).await?;
    // Se a compra passou a ter menos parcelas e esta deixou de existir, mostra a primeira.
    let mut show = id;
    if let Some(p) = old.purchase_id {
        show = sqlx::query_scalar(
            "SELECT id FROM transactions WHERE household_id=$1 AND purchase_id=$2 AND deleted_at IS NULL
             ORDER BY (id=$3) DESC, installment_no LIMIT 1",
        )
        .bind(house.actor.household)
        .bind(p)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(id);
    }
    tx.commit().await?;
    Ok(Redirect::to(&format!("/transactions/{show}?ok=salvo")).into_response())
}

#[derive(Template)]
#[template(path = "delete.html")]
struct DeleteTemplate {
    p: Page,
    id: Uuid,
    version: i32,
    question: String,
    scope: String,
    /// Valor já pago que será estornado; vazio se não houver pagamento.
    paid: String,
    back: &'static str,
}

/// Confirmação explícita antes de excluir: nada é apagado por um único toque.
pub async fn confirm_delete(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Path((id, action)): Path<(Uuid, String)>,
    Query(q): QueryMap,
) -> Result<Response> {
    if action != "delete" {
        return Err(AppError::NotFound);
    }
    let hid = house.actor.household;
    let mut conn = st.db.acquire().await?;
    let t = ledger::get(&mut conn, hid, id).await?;
    if t.deleted {
        return Ok(Redirect::to(&format!("/transactions/{id}")).into_response());
    }
    let mut amount = t.amount_cents;
    let mut scope = String::new();
    if let Some(p) = t.purchase_id {
        let (total, count, ..) = purchase_summary(&mut conn, hid, p).await?;
        amount = total;
        if count > 1 {
            scope = format!("A exclusão vale para a compra inteira, com {count} parcelas.");
        }
    } else if t.has_parts || t.split_of.is_some() {
        amount = sqlx::query_scalar(
            "SELECT COALESCE(SUM(amount_cents),0)::bigint FROM transactions
             WHERE household_id=$1 AND (id=$2 OR split_of=$2) AND deleted_at IS NULL",
        )
        .bind(hid)
        .bind(t.split_of.unwrap_or(id))
        .fetch_one(&mut *conn)
        .await?;
        scope = "Os pagamentos parciais ligados a este lançamento também serão excluídos.".into();
    }
    let what = match t.kind.as_str() {
        "income" => "a receita",
        "transfer" => "a transferência",
        _ => "a despesa",
    };
    let paid = if ledger::card_payment_exists(&mut conn, hid, &t).await? {
        money::brl(
            sqlx::query_scalar(
                "SELECT COALESCE(SUM(amount_cents),0)::bigint FROM transactions
                 WHERE household_id=$1 AND (id=$2 OR purchase_id=$3) AND status='settled' AND deleted_at IS NULL",
            )
            .bind(hid)
            .bind(id)
            .bind(t.purchase_id)
            .fetch_one(&mut *conn)
            .await?,
        )
    } else {
        String::new()
    };
    render(DeleteTemplate {
        p: Page::new(&house, &csrf, "Excluir lançamento", "list", ""),
        id,
        version: t.version,
        question: format!(
            "Excluir {what} {} no valor de {}?",
            t.description,
            money::brl(amount)
        ),
        scope,
        paid,
        back: if field(&q, "from") == "cards" {
            "/cards"
        } else {
            "/transactions"
        },
    })
    .map(IntoResponse::into_response)
}

pub async fn action(
    State(st): State<AppState>,
    house: House,
    Path((id, action)): Path<(Uuid, String)>,
    axum::Form(v): FormMap,
) -> Result<Response> {
    let mut tx = st.db.begin().await?;
    let to = match action.as_str() {
        "settle" => {
            ledger::settle(
                &mut tx,
                house.actor,
                id,
                date_field(&v, "on")?.unwrap_or_else(dates::today),
            )
            .await?;
            format!("/transactions/{id}?ok=pago")
        }
        "partial" => {
            ledger::settle_part(
                &mut tx,
                house.actor,
                id,
                money::parse(field(&v, "amount"))
                    .ok_or_else(|| AppError::invalid("Valor inválido."))?,
                date_field(&v, "on")?.unwrap_or_else(dates::today),
                field(&v, "version").parse().unwrap_or(0),
            )
            .await?;
            format!("/transactions/{id}?ok=pago")
        }
        "delete" => {
            let seen = field(&v, "version");
            let current = ledger::get(&mut tx, house.actor.household, id).await?;
            if !seen.is_empty() && seen.parse() != Ok(current.version) {
                return Err(AppError::invalid(
                    "Este lançamento mudou. Confira os dados e confirme de novo.",
                ));
            }
            let reverse = field(&v, "reverse_payment") == "yes";
            ledger::set_deleted(&mut tx, house.actor, id, true, reverse).await?;
            format!("/transactions/{id}?ok=excluido")
        }
        "restore" => {
            ledger::set_deleted(&mut tx, house.actor, id, false, false).await?;
            format!("/transactions/{id}?ok=restaurado")
        }
        _ => return Err(AppError::NotFound),
    };
    tx.commit().await?;
    Ok(Redirect::to(&to).into_response())
}
