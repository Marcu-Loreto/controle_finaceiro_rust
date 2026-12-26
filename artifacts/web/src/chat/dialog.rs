//! Máquina de estados da conversa: coletando → aguardando confirmação → confirmado / corrigindo / cancelado / expirado.
//! Toda a resposta a uma mensagem roda dentro de uma transação do chamador.
use super::parse::{self, CategoryMatch, Entry, Intent, Pay, QueryKind, Term};
use crate::{
    AppState, dates,
    error::{AppError, Result},
    finance, household,
    ledger::{self, Actor, NewTx},
    money,
};
use chrono::NaiveDate;
use redis::AsyncCommands;
use serde::{Deserialize, Serialize};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

pub const TTL_SECS: u64 = 600;

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Draft {
    pub income: bool,
    pub amount: Option<i64>,
    pub category: Option<(Uuid, String)>,
    pub category_options: Vec<(Uuid, String)>,
    pub description: String,
    /// "pix", "credito"... ou "cartao" / "voucher" enquanto falta especificar.
    pub payment: Option<String>,
    pub voucher: Option<String>,
    pub card: Option<(Uuid, String)>,
    pub installments: Option<u32>,
    pub parceled: bool,
    pub date: Option<NaiveDate>,
    pub planned: bool,
    pub family: bool,
}

pub struct Contact {
    pub instance: String,
    pub phone: String,
}

struct Ctx<'a> {
    st: &'a AppState,
    contact: &'a Contact,
    actor: Actor,
    house_name: String,
    user_name: String,
    dict: Vec<Term>,
    today: NaiveDate,
}

impl Ctx<'_> {
    fn key(&self) -> String {
        format!(
            "casa:conv:{}:{}:{}",
            self.actor.household, self.contact.instance, self.contact.phone
        )
    }
    async fn remember(&self, draft: Uuid) {
        if let Some(mut r) = self.st.redis.clone() {
            let _: redis::RedisResult<()> = r.set_ex(self.key(), draft.to_string(), TTL_SECS).await;
        }
    }
    async fn forget(&self) {
        if let Some(mut r) = self.st.redis.clone() {
            let _: redis::RedisResult<()> = r.del(self.key()).await;
        }
    }
    /// `false` quando o Redis está ativo e o contexto de 10 minutos já venceu.
    async fn context_alive(&self, draft: Uuid) -> bool {
        match self.st.redis.clone() {
            Some(mut r) => match r.get::<_, Option<String>>(self.key()).await {
                Ok(v) => v.as_deref() == Some(draft.to_string().as_str()),
                Err(_) => true,
            },
            None => true,
        }
    }
    fn link(&self, path: &str, query: &[(&str, String)]) -> String {
        let mut url = format!("{}{}", self.st.cfg.app_base_url, path);
        if !query.is_empty() {
            let mut q = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in query {
                q.append_pair(k, v);
            }
            url = format!("{url}?{}", q.finish());
        }
        url
    }
}

struct Stored {
    id: Uuid,
    state: String,
    data: Draft,
    expired: bool,
}

pub const HELP: &str = "Posso ajudar com:\n• Gastei 250 reais de gasolina no Pix\n• supermercado 380\n• Recebi 5 mil de salário\n• Quanto gastamos no supermercado?\n• saldo · resumo · contas a pagar · últimos gastos · gastos no cartão\n• painel · relatório de gasolina deste mês\nEnvie cancelar para descartar um rascunho.";

fn digits6(text: &str) -> Option<String> {
    let n = parse::normalize(text);
    let code = n.strip_prefix("vincular ")?.trim();
    (code.len() == 6 && code.chars().all(|c| c.is_ascii_digit())).then(|| code.to_string())
}

/// Ponto de entrada único para texto e transcrição. Remetentes desconhecidos não recebem resposta.
pub async fn handle(
    st: &AppState,
    conn: &mut PgConnection,
    contact: &Contact,
    text: &str,
) -> Result<Vec<String>> {
    if let Some(code) = digits6(text) {
        return Ok(
            if household::verify_phone(conn, &contact.instance, &contact.phone, &code).await? {
                vec!["Número vinculado com sucesso. Envie menu para ver exemplos.".into()]
            } else {
                vec![] // não revela se existe desafio
            },
        );
    }
    let links: Vec<(Uuid, Uuid, String, String)> = sqlx::query_as(
        "SELECT l.household_id, l.user_id, h.name, u.name FROM phone_links l
         JOIN members m ON m.household_id=l.household_id AND m.user_id=l.user_id AND m.active
         JOIN households h ON h.id=l.household_id JOIN users u ON u.id=l.user_id
         WHERE l.instance=$1 AND l.phone=$2 AND l.revoked_at IS NULL ORDER BY h.name, h.id FOR SHARE OF l, m",
    )
    .bind(&contact.instance)
    .bind(&contact.phone)
    .fetch_all(&mut *conn)
    .await?;
    if links.is_empty() {
        return Ok(vec![]);
    }
    let mut text = text.to_string();
    let selected = if links.len() == 1 {
        0
    } else {
        let saved: Option<(Option<Uuid>, Option<String>)> = sqlx::query_as("SELECT household_id, pending_text FROM chat_contacts WHERE instance=$1 AND phone=$2 FOR UPDATE")
            .bind(&contact.instance)
            .bind(&contact.phone)
            .fetch_optional(&mut *conn)
            .await?;
        let (mut house, pending) = saved.unwrap_or((None, None));
        let normalized = parse::normalize(&text);
        if matches!(normalized.as_str(), "casa" | "trocar casa" | "mudar casa") {
            house = None;
        }
        match house.and_then(|h| links.iter().position(|l| l.0 == h)) {
            Some(i) => i,
            None => {
                let choice = normalized
                    .parse::<usize>()
                    .ok()
                    .filter(|n| pending.is_some() && *n >= 1 && *n <= links.len());
                let keep = match choice {
                    Some(_) => None,
                    None if matches!(
                        normalized.as_str(),
                        "casa" | "trocar casa" | "mudar casa"
                    ) =>
                    {
                        Some(String::new())
                    }
                    None => Some(text.clone()),
                };
                save_contact(conn, contact, choice.map(|n| links[n - 1].0), keep).await?;
                match choice {
                    Some(n) => {
                        let original = pending.unwrap_or_default();
                        if original.is_empty() {
                            return Ok(vec![format!("Casa selecionada: {}.", links[n - 1].2)]);
                        }
                        text = original;
                        n - 1
                    }
                    None => {
                        let list: Vec<String> = links
                            .iter()
                            .enumerate()
                            .map(|(i, l)| format!("{} {}", i + 1, l.2))
                            .collect();
                        return Ok(vec![format!(
                            "Você participa de mais de uma casa. Responda com o número:\n{}",
                            list.join("\n")
                        )]);
                    }
                }
            }
        }
    };
    let (hid, uid, house_name, user_name) = links[selected].clone();
    let categories: Vec<(Uuid, String, bool)> = sqlx::query_as("SELECT id, name, kind='income' FROM categories WHERE household_id=$1 AND NOT archived ORDER BY name")
        .bind(hid)
        .fetch_all(&mut *conn)
        .await?;
    let custom: Vec<(String, Uuid)> =
        sqlx::query_as("SELECT term, category_id FROM synonyms WHERE household_id=$1")
            .bind(hid)
            .fetch_all(&mut *conn)
            .await?;
    let ctx = Ctx {
        st,
        contact,
        actor: Actor {
            household: hid,
            user: uid,
        },
        house_name,
        user_name,
        dict: parse::dictionary(&categories, &custom),
        today: dates::today(),
    };
    respond(&ctx, conn, &text).await
}

async fn save_contact(
    conn: &mut PgConnection,
    c: &Contact,
    house: Option<Uuid>,
    pending: Option<String>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO chat_contacts (instance,phone,household_id,pending_text) VALUES ($1,$2,$3,$4)
         ON CONFLICT (instance,phone) DO UPDATE SET household_id=$3, pending_text=$4, updated_at=now()",
    )
    .bind(&c.instance)
    .bind(&c.phone)
    .bind(house)
    .bind(pending)
    .execute(conn)
    .await?;
    Ok(())
}

async fn load(ctx: &Ctx<'_>, conn: &mut PgConnection) -> Result<Option<Stored>> {
    let row: Option<(Uuid, String, serde_json::Value, bool)> = sqlx::query_as(
        "SELECT id, state, data, expires_at <= now() FROM drafts WHERE household_id=$1 AND instance=$2 AND phone=$3 AND user_id=$4
           AND state IN ('collecting','awaiting','correcting') FOR UPDATE",
    )
    .bind(ctx.actor.household)
    .bind(&ctx.contact.instance)
    .bind(&ctx.contact.phone)
    .bind(ctx.actor.user)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((id, state, data, mut expired)) = row else {
        return Ok(None);
    };
    if !expired {
        expired = !ctx.context_alive(id).await;
    }
    if expired {
        set_state(conn, id, "expired").await?;
    }
    Ok(Some(Stored {
        id,
        state,
        data: serde_json::from_value(data).map_err(anyhow::Error::from)?,
        expired,
    }))
}

async fn set_state(conn: &mut PgConnection, id: Uuid, state: &str) -> Result<()> {
    sqlx::query("UPDATE drafts SET state=$2, data = data - 'pending' WHERE id=$1")
        .bind(id)
        .bind(state)
        .execute(conn)
        .await?;
    Ok(())
}

async fn store(
    ctx: &Ctx<'_>,
    conn: &mut PgConnection,
    id: Option<Uuid>,
    state: &str,
    d: &Draft,
) -> Result<Uuid> {
    let data = serde_json::to_value(d).map_err(anyhow::Error::from)?;
    let id = match id {
        Some(id) => {
            sqlx::query("UPDATE drafts SET state=$2, data=$3, revision=revision+1, expires_at=now()+interval '10 minutes' WHERE id=$1").bind(id).bind(state).bind(data).execute(conn).await?;
            id
        }
        None => {
            let id = Uuid::new_v4();
            sqlx::query("INSERT INTO drafts (id,household_id,user_id,instance,phone,state,data,expires_at) VALUES ($1,$2,$3,$4,$5,$6,$7,now()+interval '10 minutes')")
                .bind(id)
                .bind(ctx.actor.household)
                .bind(ctx.actor.user)
                .bind(&ctx.contact.instance)
                .bind(&ctx.contact.phone)
                .bind(state)
                .bind(data)
                .execute(conn)
                .await?;
            id
        }
    };
    ctx.remember(id).await;
    Ok(id)
}

async fn respond(ctx: &Ctx<'_>, conn: &mut PgConnection, text: &str) -> Result<Vec<String>> {
    let normalized = parse::normalize(text);
    let intent = parse::parse(text, ctx.today, &ctx.dict);
    let draft = load(ctx, conn).await?;
    let confirmation_word = matches!(
        normalized.as_str(),
        "1" | "confirmar" | "2" | "corrigir" | "3"
    );

    // Comandos globais.
    if intent == Intent::Cancel
        || (normalized == "3"
            && draft
                .as_ref()
                .is_some_and(|d| d.state == "awaiting" && !d.expired))
    {
        return Ok(vec![match draft {
            Some(d) if !d.expired => {
                set_state(conn, d.id, "cancelled").await?;
                ctx.forget().await;
                "Cancelado. Nada foi gravado.".into()
            }
            _ => "Não há rascunho em aberto. Nada foi gravado.".into(),
        }]);
    }
    if intent == Intent::Help {
        return Ok(vec![HELP.into()]);
    }

    let draft = match draft {
        Some(d) if d.expired => {
            ctx.forget().await;
            if confirmation_word {
                return Ok(vec![
                    "Esse rascunho expirou e nada foi gravado. Envie o lançamento novamente."
                        .into(),
                ]);
            }
            None
        }
        other => other,
    };
    let Some(mut d) = draft else {
        if confirmation_word {
            return Ok(vec!["Não há nada aguardando confirmação.".into()]);
        }
        return match intent {
            Intent::Entry(e) => begin(ctx, conn, e, None).await,
            other => informational(ctx, conn, other).await,
        };
    };

    // Há rascunho aberto: resposta pendente tem prioridade.
    let pending: Option<String> =
        sqlx::query_scalar("SELECT data->>'pending' FROM drafts WHERE id=$1")
            .bind(d.id)
            .fetch_one(&mut *conn)
            .await?;
    if let Some(second) = pending {
        match normalized.as_str() {
            "novo" => {
                set_state(conn, d.id, "cancelled").await?;
                return match parse::parse(&second, ctx.today, &ctx.dict) {
                    Intent::Entry(e) => begin(ctx, conn, e, None).await,
                    other => informational(ctx, conn, other).await,
                };
            }
            "manter" => {
                sqlx::query("UPDATE drafts SET data = data - 'pending' WHERE id=$1")
                    .bind(d.id)
                    .execute(&mut *conn)
                    .await?;
                return prompt(ctx, conn, d.id, d.data).await;
            }
            _ => {}
        }
    }
    if d.state == "awaiting" {
        match normalized.as_str() {
            "1" | "confirmar" => return confirm(ctx, conn, d.id, d.data).await,
            "2" | "corrigir" => {
                store(ctx, conn, Some(d.id), "correcting", &d.data).await?;
                return Ok(vec!["O que corrigir? Envie o novo valor, categoria, pagamento ou data. Ex.: 270 · mercado · débito · ontem".into()]);
            }
            _ => {}
        }
    }
    if d.state == "correcting" && !matches!(intent, Intent::Query { .. } | Intent::Link { .. }) {
        if correct(ctx, &mut d.data, text) {
            return prompt(ctx, conn, d.id, d.data).await;
        }
        return Ok(vec![
            "Não entendi a correção. Envie o valor, a categoria, o pagamento ou a data.".into(),
        ]);
    }
    if d.state == "collecting"
        && !matches!(
            intent,
            Intent::Query { .. } | Intent::Link { .. } | Intent::Entry(_)
        )
        && answer(ctx, conn, &mut d.data, text).await?
    {
        return prompt(ctx, conn, d.id, d.data).await;
    }
    match intent {
        // Uma resposta como "no pix" ou "380 no débito" pode parecer um lançamento; tenta como resposta primeiro.
        Intent::Entry(e) => {
            if d.state == "collecting"
                && (matches!(e.category, CategoryMatch::None) || e.amount.is_none())
                && answer(ctx, conn, &mut d.data, text).await?
            {
                return prompt(ctx, conn, d.id, d.data).await;
            }
            sqlx::query("UPDATE drafts SET data = jsonb_set(data, '{pending}', to_jsonb($2::text)) WHERE id=$1").bind(d.id).bind(text).execute(&mut *conn).await?;
            Ok(vec!["Você já tem um lançamento em andamento. Responda MANTER para continuar com ele ou NOVO para descartá-lo e registrar o que acabou de enviar.".into()])
        }
        // Consultas não perdem o rascunho.
        other @ (Intent::Query { .. } | Intent::Link { .. }) => {
            let mut out = informational(ctx, conn, other).await?;
            out.push("Seu lançamento continua em andamento.".into());
            Ok(out)
        }
        _ => {
            let mut out = prompt(ctx, conn, d.id, d.data).await?;
            out.insert(0, "Não entendi.".into());
            Ok(out)
        }
    }
}

fn draft_from(ctx: &Ctx<'_>, e: Entry) -> Draft {
    let mut d = Draft {
        income: e.income,
        amount: e.amount,
        date: e.date,
        planned: e.planned,
        installments: e.installments,
        parceled: e.parceled,
        family: e.family,
        ..Default::default()
    };
    apply_category(&mut d, e.category, ctx);
    apply_payment(&mut d, e.payment);
    d
}

fn apply_category(d: &mut Draft, m: CategoryMatch, _ctx: &Ctx<'_>) {
    match m {
        CategoryMatch::One {
            id,
            name,
            term,
            income,
        } if income == d.income => {
            // Preserva o termo original quando ele é mais informativo (ex.: CPFL, Sanasa, mercado).
            let keep = !matches!(term.as_str(), "abasteci" | "abastecemos")
                && parse::normalize(&name) != term;
            let shown = if keep { term } else { name.clone() };
            let mut chars = shown.chars();
            d.description = match chars.next() {
                Some(c)
                    if shown.len() <= 5 && keep && matches!(shown.as_str(), "cpfl" | "inss") =>
                {
                    format!("{}{}", c.to_uppercase(), chars.as_str()).to_uppercase()
                }
                Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
                None => String::new(),
            };
            d.category = Some((id, name));
            d.category_options.clear();
        }
        CategoryMatch::Many(options) => {
            d.category = None;
            d.category_options = options;
        }
        _ => {}
    }
}

fn apply_payment(d: &mut Draft, p: Option<Pay>) {
    match p {
        Some(Pay::Method(m)) => {
            d.payment = Some(m.into());
            d.voucher = None;
            if m != "credito" {
                d.card = None;
            }
        }
        Some(Pay::Card) => d.payment = Some("cartao".into()),
        Some(Pay::Voucher(v)) => {
            d.payment = Some("voucher".into());
            d.voucher = v.map(str::to_string);
        }
        None => {}
    }
}

async fn begin(
    ctx: &Ctx<'_>,
    conn: &mut PgConnection,
    e: Entry,
    id: Option<Uuid>,
) -> Result<Vec<String>> {
    let d = draft_from(ctx, e);
    let id = store(ctx, conn, id, "collecting", &d).await?;
    prompt(ctx, conn, id, d).await
}

async fn cards(conn: &mut PgConnection, hid: Uuid) -> Result<Vec<(Uuid, String)>> {
    Ok(sqlx::query_as(
        "SELECT id, nickname FROM cards WHERE household_id=$1 AND NOT archived ORDER BY nickname",
    )
    .bind(hid)
    .fetch_all(conn)
    .await?)
}

enum Missing {
    Amount,
    Category,
    Payment,
    CardKind,
    Voucher,
    Card(Vec<(Uuid, String)>),
    Installments,
}

async fn missing(ctx: &Ctx<'_>, conn: &mut PgConnection, d: &mut Draft) -> Result<Option<Missing>> {
    if d.amount.is_none() {
        return Ok(Some(Missing::Amount));
    }
    if d.category.is_none() {
        return Ok(Some(Missing::Category));
    }
    if d.income {
        return Ok(None);
    }
    match d.payment.as_deref() {
        None => return Ok(Some(Missing::Payment)),
        Some("cartao") => return Ok(Some(Missing::CardKind)),
        Some("voucher") if d.voucher.is_none() => return Ok(Some(Missing::Voucher)),
        Some("credito") => {
            if d.card.is_none() {
                let mut list = cards(conn, ctx.actor.household).await?;
                if list.len() == 1 {
                    d.card = list.pop();
                } else {
                    return Ok(Some(Missing::Card(list)));
                }
            }
            if d.parceled && d.installments.is_none() {
                return Ok(Some(Missing::Installments));
            }
        }
        _ => {}
    }
    Ok(None)
}

/// Pergunta apenas o campo ausente ou mostra o resumo para confirmação.
async fn prompt(
    ctx: &Ctx<'_>,
    conn: &mut PgConnection,
    id: Uuid,
    mut d: Draft,
) -> Result<Vec<String>> {
    let m = missing(ctx, conn, &mut d).await?;
    let question = match m {
        Some(Missing::Amount) => Some("Qual é o valor?".to_string()),
        Some(Missing::Category) if !d.category_options.is_empty() => {
            Some(format!("Qual categoria: {}?", d.category_options.iter().map(|c| c.1.clone()).collect::<Vec<_>>().join(" ou ")))
        }
        Some(Missing::Category) => Some("Qual é a categoria? Ex.: supermercado, gasolina, lazer, outros.".into()),
        Some(Missing::Payment) => Some("Como foi o pagamento? Pix, débito, crédito, dinheiro, boleto, transferência, VR ou VA.".into()),
        Some(Missing::CardKind) => Some("No cartão: crédito ou débito?".into()),
        Some(Missing::Voucher) => Some("Qual voucher: VR ou VA?".into()),
        Some(Missing::Card(list)) if list.is_empty() => Some(format!("Cadastre um cartão em {} e depois envie o apelido dele. Ou envie cancelar.", ctx.link("/cards", &[]))),
        Some(Missing::Card(list)) => Some(format!("Em qual cartão? {}", list.iter().map(|c| c.1.clone()).collect::<Vec<_>>().join(", "))),
        Some(Missing::Installments) => Some("Em quantas parcelas?".into()),
        None => None,
    };
    if let Some(q) = question {
        store(ctx, conn, Some(id), "collecting", &d).await?;
        return Ok(vec![q]);
    }
    d.date.get_or_insert(ctx.today);
    store(ctx, conn, Some(id), "awaiting", &d).await?;
    let mut text = summary(ctx, &d);
    if let (Some("credito"), Some(card)) = (d.payment.as_deref(), &d.card) {
        let due = ledger::suggest_due(
            conn,
            ctx.actor.household,
            card.0,
            d.date.unwrap_or(ctx.today),
        )
        .await?;
        text = text.replace(
            "\nResponda 1",
            &format!("\nPrimeira fatura: vence {}\nResponda 1", dates::br(due)),
        );
    }
    Ok(vec![text])
}

fn summary(ctx: &Ctx<'_>, d: &Draft) -> String {
    let date = d.date.unwrap_or(ctx.today);
    let mut lines = vec![
        "Confira antes de salvar:".to_string(),
        format!(
            "{}: {}",
            if d.income { "Receita" } else { "Despesa" },
            money::brl(d.amount.unwrap_or(0))
        ),
        format!(
            "{}: {}",
            if d.planned { "Vencimento" } else { "Data" },
            dates::br(date)
        ),
        format!(
            "Categoria: {}",
            d.category.as_ref().map_or("", |c| c.1.as_str())
        ),
        format!("Descrição: {}", d.description),
    ];
    if let Some(p) = &d.payment {
        let mut label = ledger::payment_label(p).to_string();
        if let Some(v) = &d.voucher {
            label = v.to_uppercase();
        }
        if let Some(c) = &d.card {
            let n = d.installments.unwrap_or(1);
            label = format!("{label} no {} em {n}x", c.1);
            if n > 1 {
                let parts = money::split(d.amount.unwrap_or(0), n);
                label = format!("{label} (1ª de {})", money::brl(parts[0]));
            }
        }
        lines.push(format!("Pagamento: {label}"));
    }
    lines.push(format!(
        "Situação: {}",
        if d.planned {
            "prevista"
        } else if d.payment.as_deref() == Some("credito") {
            "na fatura"
        } else if d.income {
            "recebida"
        } else {
            "paga"
        }
    ));
    lines.push(format!(
        "Responsável: {}",
        if d.family { "Família" } else { &ctx.user_name }
    ));
    lines.push(format!("Casa: {}", ctx.house_name));
    lines.push("Responda 1 confirmar · 2 corrigir · 3 cancelar".into());
    lines.join("\n")
}

/// Interpreta a resposta ao campo pendente.
async fn answer(ctx: &Ctx<'_>, conn: &mut PgConnection, d: &mut Draft, text: &str) -> Result<bool> {
    let n = parse::normalize(text);
    let words = parse::words_to_numbers(&n);
    Ok(match missing(ctx, conn, d).await? {
        Some(Missing::Amount) => parse::parse_amount(text)
            .map(|v| d.amount = Some(v))
            .is_some(),
        Some(Missing::Category) => {
            let m = parse::category(&n, &ctx.dict, Some(d.income));
            let ok = matches!(m, CategoryMatch::One { .. });
            if ok {
                apply_category(d, m, ctx);
            }
            ok
        }
        Some(Missing::Payment | Missing::CardKind | Missing::Voucher) => {
            let (pay, _) = parse::payment(&n);
            let ok = pay.is_some();
            apply_payment(d, pay);
            ok
        }
        Some(Missing::Card(_)) => {
            let found = cards(conn, ctx.actor.household)
                .await?
                .into_iter()
                .find(|c| format!(" {n} ").contains(&format!(" {} ", parse::normalize(&c.1))));
            let ok = found.is_some();
            d.card = found;
            ok
        }
        Some(Missing::Installments) => {
            let v = words
                .split(|c: char| !c.is_ascii_digit())
                .find_map(|p| p.parse::<u32>().ok())
                .filter(|v| (1..=48).contains(v));
            d.installments = v;
            v.is_some()
        }
        None => false,
    })
}

/// Aplica correções parciais (valor, categoria, pagamento, data, parcelas).
fn correct(ctx: &Ctx<'_>, d: &mut Draft, text: &str) -> bool {
    let n = parse::words_to_numbers(&parse::normalize(text));
    let (date, rest) = parse::extract_date(&n, ctx.today, d.planned);
    let installments = regex::Regex::new(r"\b(\d{1,2}) ?(?:x|vezes|parcelas)\b")
        .ok()
        .and_then(|r| {
            r.captures(&rest)
                .map(|c| (c[0].to_string(), c[1].parse::<u32>().unwrap_or(1)))
        });
    let rest = installments
        .as_ref()
        .map_or(rest.clone(), |i| rest.replace(&i.0, " "));
    let (pay, rest) = parse::payment(&rest);
    let cat = parse::category(&rest, &ctx.dict, Some(d.income));
    let amount = parse::parse_amount(&rest);
    let changed = date.is_some()
        || installments.is_some()
        || pay.is_some()
        || amount.is_some()
        || !matches!(cat, CategoryMatch::None);
    if let Some(v) = date {
        d.date = Some(v);
    }
    if let Some((_, v)) = installments {
        d.installments = Some(v.clamp(1, 48));
    }
    if let Some(v) = amount {
        d.amount = Some(v);
    }
    apply_payment(d, pay);
    apply_category(d, cat, ctx);
    changed
}

async fn confirm(
    ctx: &Ctx<'_>,
    conn: &mut PgConnection,
    id: Uuid,
    d: Draft,
) -> Result<Vec<String>> {
    // Consumo atômico do rascunho; autorização já foi revalidada (vínculo e membro travados).
    let mut sp = conn.begin().await?;
    let claimed = sqlx::query("UPDATE drafts SET state='confirmed' WHERE id=$1 AND state='awaiting' AND expires_at > now()").bind(id).execute(&mut *sp).await?;
    if claimed.rows_affected() != 1 {
        return Ok(vec!["Esse rascunho não está mais disponível.".into()]);
    }
    let date = d.date.unwrap_or(ctx.today);
    let payment = if d.income { None } else { d.payment.clone() };
    let wallet = match &d.voucher {
        Some(v) => Some(ledger::default_wallet(&mut sp, ctx.actor.household, v).await?),
        None => None,
    };
    let credit = payment.as_deref() == Some("credito");
    let new = NewTx {
        kind: if d.income { "income" } else { "expense" }.into(),
        description: d.description.clone(),
        amount: d.amount.unwrap_or(0),
        category: d.category.as_ref().map(|c| c.0),
        responsible: (!d.family).then_some(ctx.actor.user),
        date,
        due: d.planned.then_some(date),
        settled_on: (!d.planned && !credit).then_some(date),
        payment,
        wallet,
        card: d.card.as_ref().map(|c| c.0),
        installments: d.installments.unwrap_or(1),
        channel: "whatsapp".into(),
        origin_key: Some(format!("draft:{id}")),
        ..Default::default()
    };
    match ledger::create(&mut sp, ctx.actor, new).await {
        Ok(_) => {
            sp.commit().await?;
            ctx.forget().await;
            let t = finance::month_totals(conn, ctx.actor.household, ctx.today, ctx.today).await?;
            Ok(vec![format!(
                "Salvo. Saldo projetado de {}: {}.",
                dates::month_name(ctx.today),
                money::brl(t.projected())
            )])
        }
        Err(AppError::Invalid(m)) => {
            sp.rollback().await?;
            Ok(vec![format!(
                "Não foi possível salvar: {m} Envie 2 para corrigir ou 3 para cancelar."
            )])
        }
        Err(e) => Err(e),
    }
}

async fn informational(
    ctx: &Ctx<'_>,
    conn: &mut PgConnection,
    intent: Intent,
) -> Result<Vec<String>> {
    let hid = ctx.actor.household;
    Ok(match intent {
        Intent::Link { path, query } => vec![format!(
            "Abra (é preciso entrar na sua conta): {}",
            ctx.link(path, &query)
        )],
        Intent::Query { kind, month } => {
            let label = dates::month_name(month);
            match kind {
                QueryKind::Balance => {
                    let t = finance::month_totals(conn, hid, month, ctx.today).await?;
                    let pct = |(n, d): (i64, i64)| {
                        money::percent(n, d).unwrap_or_else(|| "Sem receita no período".into())
                    };
                    vec![format!(
                        "Família · {label} (caixa)\nEntradas: {}\nPagas: {}\nA vencer: {}\nAtrasadas de meses anteriores: {}\nSaldo realizado: {}\nSaldo projetado: {}\nComprometimento: {} realizado · {} projetado\n{}",
                        money::brl(t.received),
                        money::brl(t.paid),
                        money::brl(t.pending_expense),
                        money::brl(t.overdue),
                        money::brl(t.realized()),
                        money::brl(t.projected()),
                        pct(t.committed()),
                        pct(t.committed_projected()),
                        ctx.link("/dashboard", &[("month", dates::month_key(month))])
                    )]
                }
                QueryKind::Spent { category, family } => {
                    let (cash, benefit): (i64, i64) = sqlx::query_as(
                        "SELECT COALESCE(SUM(t.amount_cents) FILTER (WHERE w.kind='cash'),0)::bigint, COALESCE(SUM(t.amount_cents) FILTER (WHERE w.kind<>'cash'),0)::bigint
                         FROM transactions t JOIN wallets w ON w.id=t.wallet_id
                         WHERE t.household_id=$1 AND t.kind='expense' AND t.deleted_at IS NULL AND t.status<>'cancelled' AND (t.status='settled' OR t.invoice_id IS NOT NULL)
                           AND t.ref_date BETWEEN $2 AND $3 AND ($4::uuid IS NULL OR t.category_id=$4) AND ($5::uuid IS NULL OR t.responsible_id=$5)",
                    )
                    .bind(hid)
                    .bind(dates::month_start(month))
                    .bind(dates::month_end(month))
                    .bind(category.as_ref().map(|c| c.0))
                    .bind((!family).then_some(ctx.actor.user))
                    .fetch_one(conn)
                    .await?;
                    let category_id = category.as_ref().map(|c| c.0);
                    let what = category.map_or("Todas as categorias".to_string(), |c| c.1);
                    let who = if family {
                        "Família"
                    } else {
                        ctx.user_name.as_str()
                    };
                    let extra = if benefit > 0 {
                        format!(
                            " (dinheiro {}, VR/VA {})",
                            money::brl(cash),
                            money::brl(benefit)
                        )
                    } else {
                        String::new()
                    };
                    let mut filter = vec![
                        ("month", dates::month_key(month)),
                        ("basis", "consumption".into()),
                        ("kind", "expense".into()),
                    ];
                    if let Some(id) = category_id {
                        filter.push(("category", id.to_string()));
                    }
                    if !family {
                        filter.push(("member", ctx.actor.user.to_string()));
                    }
                    vec![format!(
                        "{who} · {what} · {label} (pela data da compra): {}{extra}\nDetalhes: {}",
                        money::brl(cash + benefit),
                        ctx.link("/transactions", &filter)
                    )]
                }
                QueryKind::Payables => {
                    let rows: Vec<(String, i64, NaiveDate)> = sqlx::query_as(
                        "SELECT description, amount_cents, COALESCE(due_date,ref_date) d FROM transactions
                         WHERE household_id=$1 AND kind='expense' AND status='planned' AND deleted_at IS NULL AND COALESCE(due_date,ref_date) <= $2 ORDER BY d",
                    )
                    .bind(hid)
                    .bind(dates::month_end(month))
                    .fetch_all(conn)
                    .await?;
                    if rows.is_empty() {
                        vec![format!(
                            "Família · nenhuma conta pendente até o fim de {label}."
                        )]
                    } else {
                        let total: i64 = rows.iter().map(|r| r.1).sum();
                        let list: Vec<String> = rows
                            .iter()
                            .take(5)
                            .map(|r| {
                                format!(
                                    "• {} {} {}{}",
                                    dates::br(r.2),
                                    r.0,
                                    money::brl(r.1),
                                    if r.2 < ctx.today { " (atrasada)" } else { "" }
                                )
                            })
                            .collect();
                        vec![format!(
                            "Família · a pagar até o fim de {label}: {} em {} conta(s)\n{}\nDetalhes: {}",
                            money::brl(total),
                            rows.len(),
                            list.join("\n"),
                            ctx.link(
                                "/transactions",
                                &[("status", "planned".into()), ("kind", "expense".into())]
                            )
                        )]
                    }
                }
                QueryKind::Recent => {
                    let f = ledger::Filter {
                        kind: Some("expense".into()),
                        limit: 5,
                        to: Some(ctx.today),
                        consumption: true,
                        ..Default::default()
                    };
                    let rows = ledger::list(conn, hid, &f).await?;
                    let list: Vec<String> = rows
                        .iter()
                        .map(|r| {
                            format!(
                                "• {} {} {}",
                                dates::br(r.ref_date),
                                r.description,
                                money::brl(r.amount_cents)
                            )
                        })
                        .collect();
                    vec![if list.is_empty() {
                        "Família · ainda não há gastos registrados.".into()
                    } else {
                        format!(
                            "Família · últimos gastos\n{}\nDetalhes: {}",
                            list.join("\n"),
                            ctx.link("/expenses", &[])
                        )
                    }]
                }
                QueryKind::CardSpend => {
                    let rows: Vec<(String, NaiveDate, i64)> = sqlx::query_as(
                        "SELECT k.nickname, i.due_date, SUM(t.amount_cents)::bigint FROM invoices i JOIN cards k ON k.id=i.card_id
                         JOIN transactions t ON t.invoice_id=i.id AND t.status='planned' AND t.deleted_at IS NULL
                         WHERE i.household_id=$1 GROUP BY k.nickname, i.due_date ORDER BY i.due_date LIMIT 6",
                    )
                    .bind(hid)
                    .fetch_all(conn)
                    .await?;
                    let list: Vec<String> = rows
                        .iter()
                        .map(|r| format!("• {} vence {}: {}", r.0, dates::br(r.1), money::brl(r.2)))
                        .collect();
                    vec![if list.is_empty() {
                        "Família · nenhuma fatura em aberto.".into()
                    } else {
                        format!(
                            "Família · faturas em aberto\n{}\nDetalhes: {}",
                            list.join("\n"),
                            ctx.link("/cards", &[])
                        )
                    }]
                }
            }
        }
        _ => vec![format!("Não entendi. {HELP}")],
    })
}
