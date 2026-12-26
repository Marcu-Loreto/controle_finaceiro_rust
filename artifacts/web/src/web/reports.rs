use super::*;
use crate::{
    dates,
    ledger::{self, Tx},
    money,
};
use axum::extract::Query;
use transactions::{FilterForm, Item, filter_form, filter_from, lookups};

async fn rows(st: &AppState, hid: Uuid, q: &mut HashMap<String, String>) -> Result<Vec<Tx>> {
    if !q.contains_key("month") && field(q, "from").is_empty() && field(q, "to").is_empty() {
        q.insert("month".into(), dates::month_key(dates::today()));
    }
    let mut f = filter_from(q);
    f.deleted = false;
    f.limit = 20_000;
    ledger::list(&mut *st.db.acquire().await?, hid, &f).await
}

#[derive(Template)]
#[template(path = "reports.html")]
struct ReportTemplate {
    p: Page,
    f: FilterForm,
    criterion: &'static str,
    summary: Vec<(&'static str, String)>,
    categories: Vec<(String, String)>,
    items: Vec<Item>,
    query: String,
}

pub async fn reports(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(mut q): QueryMap,
) -> Result<Response> {
    let rows = rows(&st, house.actor.household, &mut q).await?;
    let l = lookups(&st, house.actor.household).await?;
    let consumption = field(&q, "basis") == "consumption";
    let total = |kind: &str, status: Option<&str>, class: &str| -> i64 {
        rows.iter()
            .filter(|r| {
                r.kind == kind
                    && r.status != "cancelled"
                    && status.is_none_or(|s| r.status == s)
                    && (class == "cash") == (r.wallet_kind == "cash")
            })
            .map(|r| r.amount_cents)
            .sum()
    };
    let summary = if consumption {
        vec![
            (
                "Consumo em dinheiro",
                money::brl(total("expense", None, "cash")),
            ),
            (
                "Consumo em VR/VA",
                money::brl(total("expense", None, "benefit")),
            ),
            (
                "Consumo total",
                money::brl(total("expense", None, "cash") + total("expense", None, "benefit")),
            ),
        ]
    } else {
        vec![
            (
                "Receitas recebidas",
                money::brl(total("income", Some("settled"), "cash")),
            ),
            (
                "Despesas pagas",
                money::brl(total("expense", Some("settled"), "cash")),
            ),
            (
                "Receitas previstas",
                money::brl(total("income", Some("planned"), "cash")),
            ),
            (
                "Despesas pendentes",
                money::brl(total("expense", Some("planned"), "cash")),
            ),
            (
                "Benefícios consumidos (fora do caixa)",
                money::brl(total("expense", Some("settled"), "benefit")),
            ),
        ]
    };
    let mut by: std::collections::BTreeMap<String, i64> = Default::default();
    for r in rows
        .iter()
        .filter(|r| r.kind == "expense" && r.status != "cancelled")
    {
        *by.entry(r.category.clone().unwrap_or_default())
            .or_default() += r.amount_cents;
    }
    let mut categories: Vec<_> = by.into_iter().collect();
    categories.sort_by_key(|c| -c.1);
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(q.iter().filter(|(k, v)| *k != "_csrf" && !v.is_empty()))
        .finish();
    render(ReportTemplate {
        f: filter_form(&l, &q),
        p: Page::new(&house, &csrf, "Relatórios", "reports", ""),
        criterion: if consumption {
            "Consumo: considera a data da compra; compras no cartão contam uma vez e VR/VA aparecem discriminados."
        } else {
            "Caixa: realizados pela data de liquidação e pendentes pelo vencimento."
        },
        summary,
        categories: categories
            .into_iter()
            .map(|(n, v)| (n, money::brl(v)))
            .collect(),
        items: rows.into_iter().take(300).map(Item::from).collect(),
        query,
    })
}

/// Impede que planilhas interpretem texto do usuário como fórmula.
pub fn safe_cell(s: &str) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
        format!("'{s}")
    } else {
        s.to_string()
    }
}

const HEADER: [&str; 15] = [
    "Data",
    "Tipo",
    "Descrição",
    "Categoria",
    "Valor (R$)",
    "Situação",
    "Pagamento",
    "Carteira",
    "Responsável",
    "Registrado por",
    "Canal",
    "Data da compra",
    "Vencimento",
    "Liquidação",
    "Observação",
];

fn cells(r: &Tx) -> [String; 15] {
    let d = |x: Option<chrono::NaiveDate>| x.map(dates::br).unwrap_or_default();
    let parcel = r
        .installment_no
        .zip(r.installment_count)
        .map(|(n, c)| format!(" ({n}/{c})"))
        .unwrap_or_default();
    [
        dates::br(r.settled_on.or(r.due_date).unwrap_or(r.ref_date)),
        match r.kind.as_str() {
            "income" => "Receita",
            "transfer" => "Transferência",
            _ => "Despesa",
        }
        .into(),
        safe_cell(&format!("{}{parcel}", r.description)),
        safe_cell(r.category.as_deref().unwrap_or("")),
        money::input(r.amount_cents),
        transactions::status_label(r).into(),
        r.payment_method
            .as_deref()
            .map(ledger::payment_label)
            .unwrap_or("")
            .into(),
        safe_cell(&r.wallet),
        safe_cell(r.responsible.as_deref().unwrap_or("Família")),
        safe_cell(&r.author),
        r.channel.clone(),
        dates::br(r.ref_date),
        d(r.due_date),
        d(r.settled_on),
        safe_cell(&r.note),
    ]
}

fn download(name: &str, mime: &'static str, body: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        body,
    )
        .into_response()
}

pub async fn export_csv(
    State(st): State<AppState>,
    house: House,
    Query(mut q): QueryMap,
) -> Result<Response> {
    let rows = rows(&st, house.actor.household, &mut q).await?;
    // BOM para o Excel reconhecer UTF-8; ";" é o separador usual em pt-BR.
    let mut w = csv::WriterBuilder::new()
        .delimiter(b';')
        .from_writer(vec![0xEF, 0xBB, 0xBF]);
    w.write_record(HEADER).map_err(anyhow::Error::from)?;
    for r in &rows {
        w.write_record(cells(r)).map_err(anyhow::Error::from)?;
    }
    let body = w.into_inner().map_err(|e| anyhow::anyhow!("csv: {e}"))?;
    Ok(download("casa-em-dia.csv", "text/csv; charset=utf-8", body))
}

pub async fn export_xlsx(
    State(st): State<AppState>,
    house: House,
    Query(mut q): QueryMap,
) -> Result<Response> {
    let rows = rows(&st, house.actor.household, &mut q).await?;
    let mut book = rust_xlsxwriter::Workbook::new();
    let money_format = rust_xlsxwriter::Format::new().set_num_format("#,##0.00");
    let bold = rust_xlsxwriter::Format::new().set_bold();
    let sheet = book.add_worksheet();
    let err = |e: rust_xlsxwriter::XlsxError| anyhow::anyhow!("xlsx: {e}");
    for (c, h) in HEADER.iter().enumerate() {
        sheet
            .write_string_with_format(0, c as u16, *h, &bold)
            .map_err(err)?;
    }
    for (i, r) in rows.iter().enumerate() {
        for (c, value) in cells(r).iter().enumerate() {
            if c == 4 {
                // A planilha só aceita número binário; o cálculo do sistema continua em centavos inteiros.
                sheet
                    .write_number_with_format(
                        i as u32 + 1,
                        4,
                        r.amount_cents as f64 / 100.0,
                        &money_format,
                    )
                    .map_err(err)?;
            } else {
                sheet
                    .write_string(i as u32 + 1, c as u16, value)
                    .map_err(err)?;
            }
        }
    }
    sheet.set_column_width(2, 36).map_err(err)?;
    let body = book.save_to_buffer().map_err(err)?;
    Ok(download(
        "casa-em-dia.xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        body,
    ))
}
