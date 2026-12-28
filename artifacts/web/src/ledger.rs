//! Escrita do domínio financeiro. Todas as operações recebem a casa e validam o escopo.
use crate::{
    dates,
    error::{AppError, Result},
    money,
};
use chrono::NaiveDate;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

pub const PAYMENTS: [(&str, &str); 7] = [
    ("pix", "Pix"),
    ("debito", "Débito"),
    ("credito", "Crédito"),
    ("dinheiro", "Dinheiro"),
    ("boleto", "Boleto"),
    ("transferencia", "Transferência"),
    ("voucher", "Voucher (VR/VA)"),
];
pub fn payment_label(p: &str) -> &str {
    PAYMENTS.iter().find(|x| x.0 == p).map_or(p, |x| x.1)
}

/// Quem faz a operação: usado em auditoria e autoria.
#[derive(Clone, Copy, Debug)]
pub struct Actor {
    pub household: Uuid,
    pub user: Uuid,
}

#[derive(Debug, Clone, Default)]
pub struct NewTx {
    pub kind: String,
    pub description: String,
    pub amount: i64,
    pub category: Option<Uuid>,
    /// None = família.
    pub responsible: Option<Uuid>,
    pub date: NaiveDate,
    pub due: Option<NaiveDate>,
    pub settled_on: Option<NaiveDate>,
    pub payment: Option<String>,
    pub wallet: Option<Uuid>,
    pub to_wallet: Option<Uuid>,
    pub card: Option<Uuid>,
    pub installments: u32,
    /// Mês de vencimento da primeira fatura, se ajustado.
    pub first_invoice: Option<NaiveDate>,
    pub note: String,
    pub channel: String,
    pub origin_key: Option<String>,
}

pub async fn audit(
    conn: &mut PgConnection,
    a: Actor,
    entity: &str,
    id: Option<Uuid>,
    action: &str,
    detail: Value,
) -> Result<()> {
    sqlx::query("INSERT INTO audit_log (household_id,user_id,entity,entity_id,action,detail) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(a.household)
        .bind(a.user)
        .bind(entity)
        .bind(id)
        .bind(action)
        .bind(detail)
        .execute(&mut *conn)
        .await?;
    bump(conn, a.household).await
}

/// Sinaliza às outras sessões da casa que houve mudança.
pub async fn bump(conn: &mut PgConnection, household: Uuid) -> Result<()> {
    sqlx::query("UPDATE households SET version = version + 1 WHERE id = $1")
        .bind(household)
        .execute(conn)
        .await?;
    Ok(())
}

async fn wallet_kind(conn: &mut PgConnection, hid: Uuid, id: Uuid) -> Result<String> {
    sqlx::query_scalar("SELECT kind FROM wallets WHERE household_id=$1 AND id=$2")
        .bind(hid)
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AppError::NotFound)
}

pub async fn default_wallet(conn: &mut PgConnection, hid: Uuid, kind: &str) -> Result<Uuid> {
    sqlx::query_scalar("SELECT id FROM wallets WHERE household_id=$1 AND kind=$2 ORDER BY (name='Conta') DESC, name LIMIT 1")
        .bind(hid)
        .bind(kind)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| AppError::invalid("Carteira não encontrada."))
}

async fn check_category(
    conn: &mut PgConnection,
    hid: Uuid,
    id: Uuid,
    kind: &str,
    allow_archived: bool,
) -> Result<String> {
    let row: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT name, kind, archived FROM categories WHERE household_id=$1 AND id=$2",
    )
    .bind(hid)
    .bind(id)
    .fetch_optional(conn)
    .await?;
    match row {
        Some((name, k, archived)) if k == kind && (allow_archived || !archived) => Ok(name),
        _ => Err(AppError::invalid("Escolha uma categoria válida.")),
    }
}

pub async fn check_member(conn: &mut PgConnection, hid: Uuid, user: Uuid) -> Result<()> {
    let ok: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM members WHERE household_id=$1 AND user_id=$2 AND active")
            .bind(hid)
            .bind(user)
            .fetch_optional(conn)
            .await?;
    ok.map(|_| ())
        .ok_or_else(|| AppError::invalid("Responsável não é membro ativo desta casa."))
}

struct Card {
    closing: u32,
    due: u32,
}
async fn card(conn: &mut PgConnection, hid: Uuid, id: Uuid) -> Result<Card> {
    let row: Option<(i32, i32)> = sqlx::query_as(
        "SELECT closing_day, due_day FROM cards WHERE household_id=$1 AND id=$2 AND NOT archived",
    )
    .bind(hid)
    .bind(id)
    .fetch_optional(conn)
    .await?;
    row.map(|(c, d)| Card {
        closing: c as u32,
        due: d as u32,
    })
    .ok_or_else(|| AppError::invalid("Escolha um cartão válido."))
}

/// Vencimento sugerido da primeira fatura.
pub async fn suggest_due(
    conn: &mut PgConnection,
    hid: Uuid,
    card_id: Uuid,
    date: NaiveDate,
) -> Result<NaiveDate> {
    let c = card(conn, hid, card_id).await?;
    Ok(dates::invoice_cycle(date, c.closing, c.due).1)
}

/// Fatura de um mês de vencimento, criando se necessário.
async fn invoice_for(
    conn: &mut PgConnection,
    hid: Uuid,
    card_id: Uuid,
    c: &Card,
    due_month: NaiveDate,
) -> Result<(Uuid, NaiveDate)> {
    let close_month = if c.due > c.closing {
        due_month
    } else {
        dates::add_months(due_month, -1)
    };
    let (closing, due) = dates::cycle_for_close_month(close_month, c.closing, c.due);
    let row: (Uuid, NaiveDate) = sqlx::query_as(
        "INSERT INTO invoices (id,household_id,card_id,competence,closing_date,due_date) VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (card_id,competence) DO UPDATE SET paid_on = NULL RETURNING id, due_date",
    )
    .bind(Uuid::new_v4())
    .bind(hid)
    .bind(card_id)
    .bind(dates::month_start(due))
    .bind(closing)
    .bind(due)
    .fetch_one(conn)
    .await?;
    Ok(row)
}

struct Row<'a> {
    id: Uuid,
    n: &'a NewTx,
    description: &'a str,
    amount: i64,
    due: Option<NaiveDate>,
    settled: Option<NaiveDate>,
    wallet: Uuid,
    invoice: Option<Uuid>,
    purchase: Option<Uuid>,
    installment: Option<(i32, i32)>,
    origin: Option<String>,
}

async fn insert_row(conn: &mut PgConnection, a: Actor, r: Row<'_>) -> Result<bool> {
    let res = sqlx::query(
        "INSERT INTO transactions (id,household_id,kind,description,amount_cents,category_id,responsible_id,ref_date,due_date,settled_on,status,
           payment_method,wallet_id,to_wallet_id,card_id,invoice_id,purchase_id,installment_no,installment_count,author_id,channel,note,origin_key)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23)
         ON CONFLICT (household_id, origin_key) DO NOTHING",
    )
    .bind(r.id)
    .bind(a.household)
    .bind(&r.n.kind)
    .bind(r.description)
    .bind(r.amount)
    .bind(r.n.category)
    .bind(r.n.responsible)
    .bind(r.n.date)
    .bind(r.due)
    .bind(r.settled)
    .bind(if r.settled.is_some() { "settled" } else { "planned" })
    .bind(&r.n.payment)
    .bind(r.wallet)
    .bind(r.n.to_wallet)
    .bind(r.n.card)
    .bind(r.invoice)
    .bind(r.purchase)
    .bind(r.installment.map(|x| x.0))
    .bind(r.installment.map(|x| x.1))
    .bind(a.user)
    .bind(&r.n.channel)
    .bind(&r.n.note)
    .bind(r.origin)
    .execute(conn)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Cria lançamento (ou parcelas). Idempotente quando `origin_key` é informado.
pub async fn create(conn: &mut PgConnection, a: Actor, mut n: NewTx) -> Result<Vec<Uuid>> {
    if n.amount <= 0 {
        return Err(AppError::invalid("Informe um valor maior que zero."));
    }
    if n.description.chars().count() > 200 || n.note.chars().count() > 1000 {
        return Err(AppError::invalid("Texto longo demais."));
    }
    if let Some(key) = &n.origin_key {
        let existing: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM transactions WHERE household_id=$1 AND (origin_key=$2 OR origin_key=$2||'#1')")
            .bind(a.household)
            .bind(key)
            .fetch_all(&mut *conn)
            .await?;
        if !existing.is_empty() {
            return Ok(existing);
        }
    }
    check_member(conn, a.household, a.user).await?;
    if let Some(r) = n.responsible {
        check_member(conn, a.household, r).await?;
    }
    let mut description = n.description.trim().to_string();
    match n.kind.as_str() {
        "expense" | "income" => {
            let cat = n
                .category
                .ok_or_else(|| AppError::invalid("Escolha a categoria."))?;
            let name = check_category(conn, a.household, cat, &n.kind, false).await?;
            if description.is_empty() {
                let mut chars = name.chars();
                description = chars
                    .next()
                    .map(|c| c.to_uppercase().chain(chars).collect())
                    .unwrap_or_default();
            }
            n.to_wallet = None;
        }
        "transfer" => {
            n.category = None;
            n.payment = None;
            n.card = None;
            if description.is_empty() {
                description = "Transferência entre carteiras".into();
            }
        }
        _ => return Err(AppError::invalid("Tipo inválido.")),
    }
    if let Some(p) = &n.payment {
        if !PAYMENTS.iter().any(|x| x.0 == p) {
            return Err(AppError::invalid("Forma de pagamento inválida."));
        }
    }
    if n.kind == "expense" && n.payment.is_none() {
        return Err(AppError::invalid("Informe a forma de pagamento."));
    }
    let voucher = n.payment.as_deref() == Some("voucher");
    let wallet = match n.wallet {
        Some(w) => w,
        None if voucher => return Err(AppError::invalid("Escolha a carteira VR ou VA.")),
        None => default_wallet(conn, a.household, "cash").await?,
    };
    let kind_w = wallet_kind(conn, a.household, wallet).await?;
    match n.kind.as_str() {
        "expense" if voucher != (kind_w != "cash") => {
            return Err(AppError::invalid(
                "Voucher usa carteira VR/VA; outras formas usam dinheiro.",
            ));
        }
        "transfer" => {
            let to = n
                .to_wallet
                .ok_or_else(|| AppError::invalid("Escolha a carteira de destino."))?;
            if to == wallet
                || wallet_kind(conn, a.household, to).await? != "cash"
                || kind_w != "cash"
            {
                return Err(AppError::invalid(
                    "Transferências são entre carteiras de dinheiro diferentes.",
                ));
            }
            n.settled_on.get_or_insert(n.date);
        }
        _ => {}
    }

    let credit = n.payment.as_deref() == Some("credito");
    let mut ids = Vec::new();
    if credit {
        if n.kind != "expense" {
            return Err(AppError::invalid("Receitas não usam crédito."));
        }
        let card_id = n
            .card
            .ok_or_else(|| AppError::invalid("Escolha o cartão."))?;
        let c = card(conn, a.household, card_id).await?;
        let count = n.installments.max(1);
        if count > 48 || i64::from(count) > n.amount {
            return Err(AppError::invalid("Quantidade de parcelas inválida."));
        }
        let first = dates::month_start(
            n.first_invoice
                .unwrap_or_else(|| dates::invoice_cycle(n.date, c.closing, c.due).1),
        );
        let purchase = Uuid::new_v4();
        for (i, value) in money::split(n.amount, count).into_iter().enumerate() {
            let (invoice, due) = invoice_for(
                conn,
                a.household,
                card_id,
                &c,
                dates::add_months(first, i as i32),
            )
            .await?;
            let id = Uuid::new_v4();
            let origin = n.origin_key.as_ref().map(|k| format!("{k}#{}", i + 1));
            let row = Row {
                id,
                n: &n,
                description: &description,
                amount: value,
                due: Some(due),
                settled: None,
                wallet,
                invoice: Some(invoice),
                purchase: Some(purchase),
                installment: Some((i as i32 + 1, count as i32)),
                origin,
            };
            if !insert_row(conn, a, row).await? {
                return Err(AppError::invalid("Este lançamento já foi registrado."));
            }
            ids.push(id);
        }
    } else {
        n.card = None;
        let id = Uuid::new_v4();
        let row = Row {
            id,
            n: &n,
            description: &description,
            amount: n.amount,
            due: n.due,
            settled: n.settled_on,
            wallet,
            invoice: None,
            purchase: None,
            installment: None,
            origin: n.origin_key.clone(),
        };
        if !insert_row(conn, a, row).await? {
            return Err(AppError::invalid("Este lançamento já foi registrado."));
        }
        ids.push(id);
    }
    audit(conn, a, "transaction", ids.first().copied(), "criado", json!({"descricao": description, "valor": n.amount, "canal": n.channel, "parcelas": ids.len()})).await?;
    Ok(ids)
}

#[derive(sqlx::FromRow, Debug, Clone, serde::Serialize)]
pub struct Tx {
    pub id: Uuid,
    pub kind: String,
    pub description: String,
    pub amount_cents: i64,
    pub category_id: Option<Uuid>,
    pub category: Option<String>,
    pub responsible_id: Option<Uuid>,
    pub responsible: Option<String>,
    pub author: String,
    pub ref_date: NaiveDate,
    pub due_date: Option<NaiveDate>,
    pub settled_on: Option<NaiveDate>,
    pub status: String,
    pub payment_method: Option<String>,
    pub wallet_id: Uuid,
    pub wallet_kind: String,
    pub wallet: String,
    pub card: Option<String>,
    pub invoice_id: Option<Uuid>,
    pub purchase_id: Option<Uuid>,
    pub installment_no: Option<i32>,
    pub installment_count: Option<i32>,
    pub recurrence_id: Option<Uuid>,
    pub channel: String,
    pub note: String,
    pub version: i32,
    pub deleted: bool,
    /// Parte liquidada de outro compromisso.
    pub split_of: Option<Uuid>,
    /// Saldo restante de um compromisso com baixa parcial.
    pub has_parts: bool,
}

pub const TX_SELECT: &str = "SELECT t.id,t.kind,t.description,t.amount_cents,t.category_id,c.name category,t.responsible_id,r.name responsible,au.name author,
  t.ref_date,t.due_date,t.settled_on,t.status,t.payment_method,t.wallet_id,w.kind wallet_kind,w.name wallet,k.nickname card,t.invoice_id,t.purchase_id,
  t.installment_no,t.installment_count,t.recurrence_id,t.channel,t.note,t.version,(t.deleted_at IS NOT NULL) deleted,t.split_of,
  EXISTS (SELECT 1 FROM transactions x WHERE x.split_of=t.id AND x.deleted_at IS NULL) has_parts
  FROM transactions t JOIN wallets w ON w.id=t.wallet_id JOIN users au ON au.id=t.author_id
  LEFT JOIN categories c ON c.id=t.category_id LEFT JOIN users r ON r.id=t.responsible_id LEFT JOIN cards k ON k.id=t.card_id ";

/// Filtros do extrato, relatórios e exportações. `basis` = "cash" (liquidação/vencimento) ou "consumption" (data da compra).
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub consumption: bool,
    pub kind: Option<String>,
    pub category: Option<Uuid>,
    /// Some(None) = família.
    pub member: Option<Option<Uuid>>,
    pub payment: Option<String>,
    pub channel: Option<String>,
    pub status: Option<String>,
    pub wallet_class: Option<String>,
    pub card: Option<Uuid>,
    pub deleted: bool,
    pub limit: i64,
}

pub async fn list(conn: &mut PgConnection, hid: Uuid, f: &Filter) -> Result<Vec<Tx>> {
    let date = if f.consumption {
        "t.ref_date"
    } else {
        "COALESCE(t.settled_on, t.due_date, t.ref_date)"
    };
    let sql = format!(
        "{TX_SELECT} WHERE t.household_id=$1 AND (t.deleted_at IS NOT NULL) = $2
         AND NOT ($2 AND t.purchase_id IS NULL AND t.installment_no IS NOT NULL)
         AND ($3::date IS NULL OR {date} >= $3) AND ($4::date IS NULL OR {date} <= $4)
         AND ($5::text IS NULL OR t.kind=$5) AND ($6::uuid IS NULL OR t.category_id=$6)
         AND (NOT $7 OR t.responsible_id IS NOT DISTINCT FROM $8)
         AND ($9::text IS NULL OR t.payment_method=$9) AND ($10::text IS NULL OR t.channel=$10)
         AND ($11::text IS NULL OR t.status=$11)
         AND ($12::text IS NULL OR ($12='cash' AND w.kind='cash') OR ($12='benefit' AND w.kind<>'cash'))
         AND ($13::uuid IS NULL OR t.card_id=$13)
         AND (NOT $15 OR t.kind<>'expense' OR t.status='settled' OR t.invoice_id IS NOT NULL)
         ORDER BY {date} DESC, t.created_at DESC, t.installment_no LIMIT $14"
    );
    Ok(sqlx::query_as::<_, Tx>(&sql)
        .bind(hid)
        .bind(f.deleted)
        .bind(f.from)
        .bind(f.to)
        .bind(&f.kind)
        .bind(f.category)
        .bind(f.member.is_some())
        .bind(f.member.flatten())
        .bind(&f.payment)
        .bind(&f.channel)
        .bind(&f.status)
        .bind(&f.wallet_class)
        .bind(f.card)
        .bind(if f.limit > 0 { f.limit } else { 5000 })
        .bind(f.consumption)
        .fetch_all(conn)
        .await?)
}

pub async fn get(conn: &mut PgConnection, hid: Uuid, id: Uuid) -> Result<Tx> {
    sqlx::query_as::<_, Tx>(&format!("{TX_SELECT} WHERE t.household_id=$1 AND t.id=$2"))
        .bind(hid)
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AppError::NotFound)
}

#[derive(Debug, Clone)]
pub struct Edit {
    pub description: String,
    pub amount: i64,
    pub category: Option<Uuid>,
    pub responsible: Option<Uuid>,
    pub date: NaiveDate,
    pub due: Option<NaiveDate>,
    pub status: String,
    pub settled_on: Option<NaiveDate>,
    pub payment: Option<String>,
    pub wallet: Uuid,
    pub note: String,
    pub version: i32,
    /// Aplicar também às próximas ocorrências da recorrência.
    pub future: bool,
    /// Correção de uma compra inteira no cartão; `None` não mexe em valor, data, cartão ou parcelas.
    pub purchase: Option<PurchaseEdit>,
}

#[derive(Debug, Clone)]
pub struct PurchaseEdit {
    pub total: i64,
    pub date: NaiveDate,
    pub card: Uuid,
    pub installments: u32,
    pub first_invoice: Option<NaiveDate>,
}

pub const PAID_CARD_PURCHASE: &str = "Esta compra já tem pagamento registrado na fatura (total ou parcial). Para preservar o histórico de pagamentos, valor, data, cartão e parcelas não podem ser alterados. Se o lançamento estiver errado, exclua-o autorizando o estorno e registre novamente.";

/// Trava as faturas ligadas ao lançamento (mesma ordem de `pay_invoice`) e diz se já houve pagamento.
pub async fn card_payment_exists(conn: &mut PgConnection, hid: Uuid, t: &Tx) -> Result<bool> {
    if t.invoice_id.is_none() {
        return Ok(false);
    }
    sqlx::query(
        "SELECT id FROM invoices WHERE household_id=$1 AND id IN
           (SELECT invoice_id FROM transactions WHERE household_id=$1 AND (id=$2 OR purchase_id=$3))
         ORDER BY id FOR UPDATE",
    )
    .bind(hid)
    .bind(t.id)
    .bind(t.purchase_id)
    .execute(&mut *conn)
    .await?;
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM transactions WHERE household_id=$1 AND (id=$2 OR purchase_id=$3)
           AND status='settled' AND deleted_at IS NULL)",
    )
    .bind(hid)
    .bind(t.id)
    .bind(t.purchase_id)
    .fetch_one(conn)
    .await?)
}

#[derive(sqlx::FromRow)]
struct Parcel {
    id: Uuid,
    amount_cents: i64,
    ref_date: NaiveDate,
    due_date: NaiveDate,
    card_id: Uuid,
}

/// Recalcula as parcelas de uma compra sem pagamento, reaproveitando as linhas existentes.
async fn reschedule(conn: &mut PgConnection, a: Actor, t: &Tx, p: &PurchaseEdit) -> Result<bool> {
    let purchase = t
        .purchase_id
        .ok_or_else(|| AppError::invalid("Este lançamento não é uma compra no cartão."))?;
    let paid = card_payment_exists(conn, a.household, t).await?;
    let rows: Vec<Parcel> = sqlx::query_as(
        "SELECT id,amount_cents,ref_date,due_date,card_id FROM transactions
         WHERE household_id=$1 AND purchase_id=$2 AND deleted_at IS NULL ORDER BY installment_no FOR UPDATE",
    )
    .bind(a.household)
    .bind(purchase)
    .fetch_all(&mut *conn)
    .await?;
    let Some(head) = rows.first() else {
        return Err(AppError::NotFound);
    };
    let total: i64 = rows.iter().map(|r| r.amount_cents).sum();
    let first_now = dates::month_start(head.due_date);
    let moved = p.date != head.ref_date || p.card != head.card_id;
    let chosen = p.first_invoice.map(dates::month_start);
    let resized = p.total != total || p.installments as usize != rows.len();
    if !moved && !resized && chosen.is_none_or(|m| m == first_now) {
        return Ok(false);
    }
    if paid {
        return Err(AppError::invalid(PAID_CARD_PURCHASE));
    }
    // O cartão atual continua válido mesmo arquivado; trocar exige um cartão ativo.
    let days: Option<(i32, i32)> = sqlx::query_as(
        "SELECT closing_day, due_day FROM cards WHERE household_id=$1 AND id=$2 AND (NOT archived OR id=$3)",
    )
    .bind(a.household)
    .bind(p.card)
    .bind(head.card_id)
    .fetch_optional(&mut *conn)
    .await?;
    let c = days
        .map(|(c, d)| Card {
            closing: c as u32,
            due: d as u32,
        })
        .ok_or_else(|| AppError::invalid("Escolha um cartão válido."))?;
    if p.total <= 0 || p.total > money::MAX_CENTS {
        return Err(AppError::invalid("Informe um valor válido."));
    }
    if !(1..=48).contains(&p.installments) || i64::from(p.installments) > p.total {
        return Err(AppError::invalid("Quantidade de parcelas inválida."));
    }
    // A primeira fatura só é recalculada se a data ou o cartão mudarem e ninguém escolher outra.
    let first = match chosen {
        Some(m) if m != first_now => m,
        _ if moved => dates::month_start(dates::invoice_cycle(p.date, c.closing, c.due).1),
        _ => first_now,
    };
    for (i, value) in money::split(p.total, p.installments)
        .into_iter()
        .enumerate()
    {
        let month = dates::add_months(first, i as i32);
        let (invoice, due) = invoice_for(conn, a.household, p.card, &c, month).await?;
        let id = match rows.get(i) {
            Some(r) => r.id,
            None => {
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO transactions (id,household_id,kind,description,amount_cents,category_id,responsible_id,ref_date,due_date,status,
                       payment_method,wallet_id,card_id,invoice_id,purchase_id,author_id,channel,note)
                     SELECT $3,household_id,kind,description,amount_cents,category_id,responsible_id,ref_date,due_date,status,
                       payment_method,wallet_id,card_id,invoice_id,purchase_id,author_id,channel,note
                     FROM transactions WHERE household_id=$1 AND id=$2",
                )
                .bind(a.household)
                .bind(head.id)
                .bind(id)
                .execute(&mut *conn)
                .await?;
                id
            }
        };
        sqlx::query(
            "UPDATE transactions SET amount_cents=$3,ref_date=$4,due_date=$5,card_id=$6,invoice_id=$7,
               installment_no=$8,installment_count=$9,version=version+1,updated_at=now()
             WHERE household_id=$1 AND id=$2",
        )
        .bind(a.household)
        .bind(id)
        .bind(value)
        .bind(p.date)
        .bind(due)
        .bind(p.card)
        .bind(invoice)
        .bind(i as i32 + 1)
        .bind(p.installments as i32)
        .execute(&mut *conn)
        .await?;
    }
    // Parcelas que deixaram de existir: exclusão lógica e desligadas da compra, para que
    // "desfazer" a compra não as traga de volta em duplicidade.
    for r in rows.iter().skip(p.installments as usize) {
        sqlx::query("UPDATE transactions SET deleted_at=now(), purchase_id=NULL, version=version+1, updated_at=now() WHERE household_id=$1 AND id=$2")
            .bind(a.household)
            .bind(r.id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(true)
}

pub async fn update(conn: &mut PgConnection, a: Actor, id: Uuid, mut e: Edit) -> Result<()> {
    let old = get(conn, a.household, id).await?;
    if old.deleted {
        return Err(AppError::invalid("Restaure o lançamento antes de editar."));
    }
    if e.amount <= 0
        || e.description.trim().is_empty()
        || e.description.chars().count() > 200
        || e.note.chars().count() > 1000
    {
        return Err(AppError::invalid("Informe descrição e valor válidos."));
    }
    if let Some(r) = e.responsible.filter(|r| Some(*r) != old.responsible_id) {
        check_member(conn, a.household, r).await?;
    }
    if old.kind != "transfer" {
        let c = e
            .category
            .ok_or_else(|| AppError::invalid("Escolha a categoria."))?;
        check_category(conn, a.household, c, &old.kind, Some(c) == old.category_id).await?;
    } else {
        e.category = None;
        e.payment = None;
        e.status = old.status.clone();
        e.settled_on = old.settled_on;
        e.wallet = old.wallet_id;
    }
    if e.future && old.has_parts {
        return Err(AppError::invalid(
            "Esta ocorrência tem pagamento parcial: corrija somente ela.",
        ));
    }
    if old.invoice_id.is_some() {
        // Parcelas preservam a soma exata (só mudam pela compra inteira) e são liquidadas pela fatura.
        if old.purchase_id.is_some() {
            if e.purchase.is_none() && e.amount != old.amount_cents {
                return Err(AppError::invalid(
                    "Para mudar o valor, corrija a compra inteira.",
                ));
            }
            e.amount = old.amount_cents;
        } else if e.amount != old.amount_cents
            && card_payment_exists(conn, a.household, &old).await?
        {
            return Err(AppError::invalid(PAID_CARD_PURCHASE));
        }
        e.payment = old.payment_method.clone();
        e.wallet = old.wallet_id;
        e.date = old.ref_date;
        e.due = old.due_date;
        e.status = old.status.clone();
        e.settled_on = old.settled_on;
    } else if e.payment.as_deref() == Some("credito")
        && old.payment_method.as_deref() != Some("credito")
    {
        return Err(AppError::invalid(
            "Para usar crédito, registre uma nova compra no cartão.",
        ));
    }
    if !matches!(e.status.as_str(), "planned" | "settled" | "cancelled") {
        return Err(AppError::invalid("Situação inválida."));
    }
    e.settled_on = (e.status == "settled").then(|| e.settled_on.unwrap_or_else(dates::today));
    let kind_w = wallet_kind(conn, a.household, e.wallet).await?;
    if old.kind == "expense"
        && (e.payment.is_none() || (e.payment.as_deref() == Some("voucher")) != (kind_w != "cash"))
    {
        return Err(AppError::invalid(
            "Forma de pagamento e carteira não combinam.",
        ));
    }
    let res = sqlx::query(
        "UPDATE transactions SET description=$3,amount_cents=$4,category_id=$5,responsible_id=$6,ref_date=$7,due_date=$8,status=$9,settled_on=$10,
           payment_method=$11,wallet_id=$12,note=$13,version=version+1,updated_at=now()
         WHERE household_id=$1 AND id=$2 AND version=$14",
    )
    .bind(a.household)
    .bind(id)
    .bind(e.description.trim())
    .bind(e.amount)
    .bind(e.category)
    .bind(e.responsible)
    .bind(e.date)
    .bind(e.due)
    .bind(&e.status)
    .bind(e.settled_on)
    .bind(&e.payment)
    .bind(e.wallet)
    .bind(&e.note)
    .bind(e.version)
    .execute(&mut *conn)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::invalid(
            "Outra pessoa alterou este lançamento. Recarregue e tente de novo.",
        ));
    }
    // Compromisso com baixa parcial: a descrição e a classificação valem para todas as partes.
    if old.has_parts || old.split_of.is_some() {
        sqlx::query("UPDATE transactions SET description=$3,category_id=$4,responsible_id=$5,note=$6 WHERE household_id=$1 AND (id=$2 OR split_of=$2)")
            .bind(a.household)
            .bind(old.split_of.unwrap_or(id))
            .bind(e.description.trim())
            .bind(e.category)
            .bind(e.responsible)
            .bind(&e.note)
            .execute(&mut *conn)
            .await?;
    }
    // Compra parcelada: dados descritivos valem para todas as parcelas.
    if let Some(p) = old.purchase_id {
        sqlx::query("UPDATE transactions SET description=$3,category_id=$4,responsible_id=$5,note=$6 WHERE household_id=$1 AND purchase_id=$2")
            .bind(a.household)
            .bind(p)
            .bind(e.description.trim())
            .bind(e.category)
            .bind(e.responsible)
            .bind(&e.note)
            .execute(&mut *conn)
            .await?;
    }
    let mut rescheduled = None;
    if let Some(p) = &e.purchase {
        if reschedule(conn, a, &old, p).await? {
            rescheduled = Some(
                json!({"total": p.total, "parcelas": p.installments, "data": p.date, "cartao": p.card}),
            );
        }
    }
    if let (true, Some(rec)) = (e.future, old.recurrence_id) {
        sqlx::query("UPDATE recurrences SET description=$3,amount_cents=$4,category_id=$5,responsible_id=$6 WHERE household_id=$1 AND id=$2")
            .bind(a.household)
            .bind(rec)
            .bind(e.description.trim())
            .bind(e.amount)
            .bind(e.category)
            .bind(e.responsible)
            .execute(&mut *conn)
            .await?;
        sqlx::query(
            "UPDATE transactions SET description=$3,amount_cents=$4,category_id=$5,responsible_id=$6,version=version+1
             WHERE household_id=$1 AND recurrence_id=$2 AND status='planned' AND invoice_id IS NULL
               AND competence > (SELECT competence FROM transactions WHERE id=$7)",
        )
        .bind(a.household)
        .bind(rec)
        .bind(e.description.trim())
        .bind(e.amount)
        .bind(e.category)
        .bind(e.responsible)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    }
    audit(conn, a, "transaction", Some(id), "alterado", json!({"antes": old, "novo_valor": e.amount, "nova_situacao": e.status, "proximas": e.future, "compra": rescheduled})).await
}

/// Liquida o mesmo compromisso previsto.
pub async fn settle(conn: &mut PgConnection, a: Actor, id: Uuid, on: NaiveDate) -> Result<()> {
    let res = sqlx::query(
        "UPDATE transactions SET status='settled', settled_on=$3, version=version+1, updated_at=now()
         WHERE household_id=$1 AND id=$2 AND status='planned' AND invoice_id IS NULL AND deleted_at IS NULL",
    )
    .bind(a.household)
    .bind(id)
    .bind(on)
    .execute(&mut *conn)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::invalid(
            "Este lançamento não está pendente (parcelas são pagas pela fatura).",
        ));
    }
    audit(
        conn,
        a,
        "transaction",
        Some(id),
        "liquidado",
        json!({"em": on}),
    )
    .await
}

/// Cria a linha liquidada de uma baixa parcial, copiando a classificação do compromisso.
async fn insert_part(
    conn: &mut PgConnection,
    a: Actor,
    from: Uuid,
    amount: i64,
    on: NaiveDate,
    wallet: Option<Uuid>,
) -> Result<()> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO transactions (id,household_id,kind,description,amount_cents,category_id,responsible_id,ref_date,due_date,settled_on,status,
           payment_method,wallet_id,card_id,invoice_id,purchase_id,installment_no,installment_count,author_id,channel,note,split_of)
         SELECT $3,household_id,kind,description,$4,category_id,responsible_id,ref_date,due_date,$5,'settled',
           payment_method,COALESCE($6,wallet_id),card_id,invoice_id,purchase_id,installment_no,installment_count,$7,'web',note,COALESCE(split_of,id)
         FROM transactions WHERE household_id=$1 AND id=$2",
    )
    .bind(a.household)
    .bind(from)
    .bind(id)
    .bind(amount)
    .bind(on)
    .bind(wallet)
    .bind(a.user)
    .execute(&mut *conn)
    .await?;
    let detail = json!({"origem": from, "valor": amount, "em": on});
    audit(
        conn,
        a,
        "transaction",
        Some(from),
        "pagamento parcial",
        detail.clone(),
    )
    .await?;
    audit(
        conn,
        a,
        "transaction",
        Some(id),
        "pagamento parcial",
        detail,
    )
    .await
}

/// Liquida parte de um compromisso: o original passa a guardar só o saldo pendente.
pub async fn settle_part(
    conn: &mut PgConnection,
    a: Actor,
    id: Uuid,
    amount: i64,
    on: NaiveDate,
    version: i32,
) -> Result<()> {
    let old = get(conn, a.household, id).await?;
    if old.deleted || old.status != "planned" || old.kind == "transfer" || old.invoice_id.is_some()
    {
        return Err(AppError::invalid(
            "Só contas e receitas previstas aceitam baixa parcial (cartão é pago pela fatura).",
        ));
    }
    if amount <= 0 || amount >= old.amount_cents {
        return Err(AppError::invalid(
            "Informe um valor maior que zero e menor que o saldo pendente.",
        ));
    }
    let res = sqlx::query(
        "UPDATE transactions SET amount_cents=amount_cents-$3, version=version+1, updated_at=now()
         WHERE household_id=$1 AND id=$2 AND version=$4 AND status='planned' AND deleted_at IS NULL AND amount_cents>$3",
    )
    .bind(a.household)
    .bind(id)
    .bind(amount)
    .bind(version)
    .execute(&mut *conn)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::invalid(
            "Outra pessoa alterou este lançamento. Recarregue e tente de novo.",
        ));
    }
    insert_part(conn, a, id, amount, on, None).await
}

/// Exclui (ou restaura) com histórico. Em compras parceladas afeta todas as parcelas.
/// Excluir uma compra com pagamento retira o pagamento do caixa: só com `reverse_payment`.
pub async fn set_deleted(
    conn: &mut PgConnection,
    a: Actor,
    id: Uuid,
    deleted: bool,
    reverse_payment: bool,
) -> Result<()> {
    let old = get(conn, a.household, id).await?;
    let paid = deleted && card_payment_exists(conn, a.household, &old).await?;
    if paid && !reverse_payment {
        return Err(AppError::invalid(
            "Esta compra já tem pagamento na fatura. Para excluir, autorize o estorno na tela de confirmação.",
        ));
    }
    if !deleted && old.purchase_id.is_none() && old.installment_no.is_some() {
        return Err(AppError::invalid(
            "Esta parcela foi substituída quando a compra foi corrigida.",
        ));
    }
    sqlx::query(
        "UPDATE transactions SET deleted_at = CASE WHEN $4 THEN now() END, version=version+1, updated_at=now()
         WHERE household_id=$1 AND (id=$2 OR ($3::uuid IS NOT NULL AND purchase_id=$3) OR id=$5 OR split_of=$5)",
    )
    .bind(a.household)
    .bind(id)
    .bind(old.purchase_id)
    .bind(deleted)
    .bind(old.split_of.unwrap_or(id))
    .execute(&mut *conn)
    .await?;
    audit(
        conn,
        a,
        "transaction",
        Some(id),
        if deleted { "excluído" } else { "restaurado" },
        json!({"descricao": old.description, "valor": old.amount_cents, "estornou_pagamento": paid}),
    )
    .await
}

/// Pagar a fatura (toda ou em parte) liquida as parcelas; não cria segunda despesa.
/// `seen_open` é o saldo que a pessoa viu na tela: impede que um reenvio pague duas vezes.
pub async fn pay_invoice(
    conn: &mut PgConnection,
    a: Actor,
    invoice: Uuid,
    on: NaiveDate,
    amount: Option<i64>,
    seen_open: Option<i64>,
    wallet: Option<Uuid>,
) -> Result<()> {
    let found: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM invoices WHERE household_id=$1 AND id=$2 FOR UPDATE")
            .bind(a.household)
            .bind(invoice)
            .fetch_optional(&mut *conn)
            .await?;
    found.ok_or(AppError::NotFound)?;
    if let Some(w) = wallet {
        if wallet_kind(conn, a.household, w).await? != "cash" {
            return Err(AppError::invalid("A fatura é paga com dinheiro."));
        }
    }
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT id, amount_cents FROM transactions WHERE household_id=$1 AND invoice_id=$2 AND status='planned' AND deleted_at IS NULL
         ORDER BY created_at, installment_no, id FOR UPDATE",
    )
    .bind(a.household)
    .bind(invoice)
    .fetch_all(&mut *conn)
    .await?;
    let open: i64 = rows.iter().map(|r| r.1).sum();
    if open == 0 {
        return Err(AppError::invalid("Não há valores em aberto nesta fatura."));
    }
    if seen_open.is_some_and(|seen| seen != open) {
        return Err(AppError::invalid(
            "A fatura mudou. Recarregue a página e tente de novo.",
        ));
    }
    let mut left = amount.unwrap_or(open);
    if left <= 0 || left > open {
        return Err(AppError::invalid(
            "Informe um valor entre zero e o saldo em aberto da fatura.",
        ));
    }
    let full = left == open;
    for (id, value) in rows {
        if left >= value {
            sqlx::query(
                "UPDATE transactions SET status='settled', settled_on=$3, wallet_id=COALESCE($4,wallet_id), version=version+1, updated_at=now()
                 WHERE household_id=$1 AND id=$2",
            )
            .bind(a.household)
            .bind(id)
            .bind(on)
            .bind(wallet)
            .execute(&mut *conn)
            .await?;
            left -= value;
        } else if left > 0 {
            sqlx::query("UPDATE transactions SET amount_cents=amount_cents-$3, version=version+1, updated_at=now() WHERE household_id=$1 AND id=$2")
                .bind(a.household)
                .bind(id)
                .bind(left)
                .execute(&mut *conn)
                .await?;
            insert_part(conn, a, id, left, on, wallet).await?;
            left = 0;
        }
    }
    if full {
        sqlx::query("UPDATE invoices SET paid_on=$3 WHERE household_id=$1 AND id=$2")
            .bind(a.household)
            .bind(invoice)
            .bind(on)
            .execute(&mut *conn)
            .await?;
    }
    let action = if full {
        "fatura paga"
    } else {
        "fatura paga em parte"
    };
    let detail = json!({"em": on, "valor": amount.unwrap_or(open)});
    audit(conn, a, "invoice", Some(invoice), action, detail).await
}

pub struct NewRecurrence {
    pub base: NewTx,
    pub day: u32,
    pub start: NaiveDate,
    pub end: Option<NaiveDate>,
}

pub async fn create_recurrence(
    conn: &mut PgConnection,
    a: Actor,
    r: NewRecurrence,
) -> Result<Uuid> {
    let b = &r.base;
    if b.amount <= 0
        || !(1..=31).contains(&r.day)
        || !matches!(b.kind.as_str(), "income" | "expense")
    {
        return Err(AppError::invalid("Informe valor e dia válidos."));
    }
    let start = dates::month_start(r.start);
    let end = r.end.map(dates::month_start);
    if end.is_some_and(|e| e < start) || start < dates::add_months(dates::today(), -24) {
        return Err(AppError::invalid("Período da recorrência inválido."));
    }
    let cat = b
        .category
        .ok_or_else(|| AppError::invalid("Escolha a categoria."))?;
    let name = check_category(conn, a.household, cat, &b.kind, false).await?;
    if let Some(u) = b.responsible {
        check_member(conn, a.household, u).await?;
    }
    if b.kind == "expense" && b.payment.is_none() {
        return Err(AppError::invalid("Informe a forma de pagamento."));
    }
    let voucher = b.payment.as_deref() == Some("voucher");
    let wallet = match b.wallet {
        Some(w) => w,
        None => default_wallet(conn, a.household, "cash").await?,
    };
    if b.kind == "expense" && voucher != (wallet_kind(conn, a.household, wallet).await? != "cash") {
        return Err(AppError::invalid(
            "Voucher usa carteira VR/VA; outras formas usam dinheiro.",
        ));
    }
    let card_id = if b.payment.as_deref() == Some("credito") {
        let c = b
            .card
            .ok_or_else(|| AppError::invalid("Escolha o cartão."))?;
        card(conn, a.household, c).await?;
        Some(c)
    } else {
        None
    };
    let desc = if b.description.trim().is_empty() {
        let mut chars = name.chars();
        chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    } else {
        b.description.trim().to_string()
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recurrences (id,household_id,kind,description,amount_cents,category_id,responsible_id,payment_method,wallet_id,card_id,day,start_month,end_month,author_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(id)
    .bind(a.household)
    .bind(&b.kind)
    .bind(&desc)
    .bind(b.amount)
    .bind(cat)
    .bind(b.responsible)
    .bind(&b.payment)
    .bind(wallet)
    .bind(card_id)
    .bind(r.day as i32)
    .bind(start)
    .bind(end)
    .bind(a.user)
    .execute(&mut *conn)
    .await?;
    audit(
        conn,
        a,
        "recurrence",
        Some(id),
        "recorrência criada",
        json!({"descricao": desc, "valor": b.amount}),
    )
    .await?;
    materialize(conn, a.household, dates::today()).await?;
    Ok(id)
}

#[derive(sqlx::FromRow)]
struct Rec {
    id: Uuid,
    kind: String,
    description: String,
    amount_cents: i64,
    category_id: Uuid,
    responsible_id: Option<Uuid>,
    payment_method: Option<String>,
    wallet_id: Uuid,
    card_id: Option<Uuid>,
    day: i32,
    start_month: NaiveDate,
    end_month: Option<NaiveDate>,
    author_id: Uuid,
}

/// Gera ocorrências até o mês informado (máximo 12 meses à frente). Chave única por série e competência.
pub async fn materialize(conn: &mut PgConnection, hid: Uuid, until: NaiveDate) -> Result<u64> {
    let until =
        dates::month_start(until).min(dates::add_months(dates::month_start(dates::today()), 12));
    let recs: Vec<Rec> = sqlx::query_as(
        "SELECT * FROM recurrences WHERE household_id=$1 AND active AND start_month <= $2",
    )
    .bind(hid)
    .bind(until)
    .fetch_all(&mut *conn)
    .await?;
    let mut created = 0;
    for r in recs {
        let last = r.end_month.map_or(until, |e| e.min(until));
        let existing: Vec<NaiveDate> =
            sqlx::query_scalar("SELECT competence FROM transactions WHERE recurrence_id=$1")
                .bind(r.id)
                .fetch_all(&mut *conn)
                .await?;
        let mut month = r.start_month;
        while month <= last {
            if !existing.contains(&month) {
                let date = dates::day_in_month(month, r.day as u32);
                let (invoice, due) = match r.card_id {
                    Some(cid) => {
                        let row: (i32, i32) =
                            sqlx::query_as("SELECT closing_day, due_day FROM cards WHERE id=$1")
                                .bind(cid)
                                .fetch_one(&mut *conn)
                                .await?;
                        let c = Card {
                            closing: row.0 as u32,
                            due: row.1 as u32,
                        };
                        let first = dates::invoice_cycle(date, c.closing, c.due).1;
                        let (i, d) =
                            invoice_for(conn, hid, cid, &c, dates::month_start(first)).await?;
                        (Some(i), d)
                    }
                    None => (None, date),
                };
                let res = sqlx::query(
                    "INSERT INTO transactions (id,household_id,kind,description,amount_cents,category_id,responsible_id,ref_date,due_date,status,payment_method,
                       wallet_id,card_id,invoice_id,recurrence_id,competence,author_id,channel)
                     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,'planned',$10,$11,$12,$13,$14,$15,$16,'system') ON CONFLICT (recurrence_id, competence) DO NOTHING",
                )
                .bind(Uuid::new_v4())
                .bind(hid)
                .bind(&r.kind)
                .bind(&r.description)
                .bind(r.amount_cents)
                .bind(r.category_id)
                .bind(r.responsible_id)
                .bind(date)
                .bind(due)
                .bind(&r.payment_method)
                .bind(r.wallet_id)
                .bind(r.card_id)
                .bind(invoice)
                .bind(r.id)
                .bind(month)
                .bind(r.author_id)
                .execute(&mut *conn)
                .await?;
                created += res.rows_affected();
            }
            month = dates::add_months(month, 1);
        }
    }
    if created > 0 {
        bump(conn, hid).await?;
    }
    Ok(created)
}

/// Encerra a série e remove ocorrências futuras ainda previstas.
pub async fn end_recurrence(conn: &mut PgConnection, a: Actor, id: Uuid) -> Result<()> {
    let res = sqlx::query("UPDATE recurrences SET active=false WHERE household_id=$1 AND id=$2")
        .bind(a.household)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE transactions SET deleted_at=now() WHERE household_id=$1 AND recurrence_id=$2 AND status='planned' AND ref_date > $3 AND deleted_at IS NULL")
        .bind(a.household)
        .bind(id)
        .bind(dates::today())
        .execute(&mut *conn)
        .await?;
    audit(
        conn,
        a,
        "recurrence",
        Some(id),
        "recorrência encerrada",
        json!({}),
    )
    .await
}
