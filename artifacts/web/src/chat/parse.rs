//! Interpretador determinístico em português. Sem LLM, embeddings ou IA generativa.
//! Regras ordenadas, expressões regulares e dicionário de sinônimos por casa.
use crate::{dates, money};
use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;

pub fn normalize(text: &str) -> String {
    let lower: String = text
        .to_lowercase()
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    let cleaned: String = lower
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || ",./$?".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    cleaned
        .split_whitespace()
        .map(|w| {
            w.trim_end_matches(['.', ','])
                .trim_start_matches([',', '.'])
        })
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone)]
pub struct Term {
    pub term: String,
    pub category: Uuid,
    pub name: String,
    pub income: bool,
    /// Sinônimo definido pela casa tem prioridade sobre o padrão.
    pub custom: bool,
}

const DEFAULT_SYNONYMS: &[(&str, &str)] = &[
    ("cpfl", "luz"),
    ("energia", "luz"),
    ("conta de luz", "luz"),
    ("eletricidade", "luz"),
    ("sanasa", "água"),
    ("conta de agua", "água"),
    ("abasteci", "gasolina"),
    ("abastecemos", "gasolina"),
    ("abastecimento", "gasolina"),
    ("etanol", "gasolina"),
    ("combustivel", "gasolina"),
    ("alcool", "gasolina"),
    ("mercado", "supermercado"),
    ("feira", "supermercado"),
    ("almoco", "refeição"),
    ("jantar", "refeição"),
    ("restaurante", "refeição"),
    ("marmita", "refeição"),
    ("padaria", "lanche"),
    ("cafe", "lanche"),
    ("uber", "transporte"),
    ("onibus", "transporte"),
    ("metro", "transporte"),
    ("taxi", "transporte"),
    ("pedagio", "transporte"),
    ("99pop", "transporte"),
    ("remedio", "farmácia"),
    ("drogaria", "farmácia"),
    ("medico", "saúde"),
    ("dentista", "saúde"),
    ("consulta medica", "saúde"),
    ("plano de saude", "saúde"),
    ("netflix", "assinaturas"),
    ("spotify", "assinaturas"),
    ("assinatura", "assinaturas"),
    ("wifi", "internet"),
    ("banda larga", "internet"),
    ("telefone", "celular"),
    ("botijao", "gás"),
    ("escola", "educação"),
    ("curso", "educação"),
    ("faculdade", "educação"),
    ("cinema", "lazer"),
    ("pro labore", "pró-labore"),
    ("freela", "serviços"),
    ("servico", "serviços"),
    ("inss", "aposentadoria"),
    ("rendimento", "rendimentos"),
    ("dividendos", "rendimentos"),
];

/// Monta o dicionário: nomes das categorias, sinônimos padrão e da casa.
pub fn dictionary(categories: &[(Uuid, String, bool)], custom: &[(String, Uuid)]) -> Vec<Term> {
    let mut terms: Vec<Term> = Vec::new();
    for (term, id) in custom {
        if let Some(c) = categories.iter().find(|c| c.0 == *id) {
            terms.push(Term {
                term: normalize(term),
                category: *id,
                name: c.1.clone(),
                income: c.2,
                custom: true,
            });
        }
    }
    let defaults = DEFAULT_SYNONYMS.iter().filter_map(|(t, cat)| {
        categories
            .iter()
            .find(|c| c.1 == *cat)
            .map(|c| (t.to_string(), c))
    });
    let names = categories.iter().map(|c| (normalize(&c.1), c));
    for (term, c) in names.chain(defaults) {
        if !terms.iter().any(|x| x.term == term) {
            terms.push(Term {
                term,
                category: c.0,
                name: c.1.clone(),
                income: c.2,
                custom: false,
            });
        }
    }
    terms
}

fn word_value(w: &str) -> Option<u64> {
    Some(match w {
        "zero" => 0,
        "um" | "uma" => 1,
        "dois" | "duas" => 2,
        "tres" => 3,
        "quatro" => 4,
        "cinco" => 5,
        "seis" => 6,
        "sete" => 7,
        "oito" => 8,
        "nove" => 9,
        "dez" => 10,
        "onze" => 11,
        "doze" => 12,
        "treze" => 13,
        "quatorze" | "catorze" => 14,
        "quinze" => 15,
        "dezesseis" => 16,
        "dezessete" => 17,
        "dezoito" => 18,
        "dezenove" => 19,
        "vinte" => 20,
        "trinta" => 30,
        "quarenta" => 40,
        "cinquenta" => 50,
        "sessenta" => 60,
        "setenta" => 70,
        "oitenta" => 80,
        "noventa" => 90,
        "cem" | "cento" => 100,
        "duzentos" | "duzentas" => 200,
        "trezentos" | "trezentas" => 300,
        "quatrocentos" | "quatrocentas" => 400,
        "quinhentos" | "quinhentas" => 500,
        "seiscentos" | "seiscentas" => 600,
        "setecentos" | "setecentas" => 700,
        "oitocentos" | "oitocentas" => 800,
        "novecentos" | "novecentas" => 900,
        _ => return None,
    })
}

/// Converte números por extenso em dígitos ("duzentos e oitenta" → "280", "5 mil" → "5000").
pub fn words_to_numbers(text: &str) -> String {
    let w: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let digit = w[i]
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '.')
            && w.get(i + 1) == Some(&"mil");
        let article = matches!(w[i], "um" | "uma")
            && !matches!(
                w.get(i + 1),
                Some(&("mil" | "real" | "reais" | "centavo" | "centavos"))
            );
        if !(digit || w[i] == "mil" || (word_value(w[i]).is_some() && !article)) {
            out.push(w[i].to_string());
            i += 1;
            continue;
        }
        // Acumula em centavos para aceitar "1,5 mil" sem ponto flutuante.
        let (mut total, mut group) = (0i64, 0i64);
        while i < w.len() {
            if let Some(v) = word_value(w[i]) {
                group += v as i64 * 100;
            } else if w[i] == "mil" {
                total += if group == 0 { 100 } else { group } * 1000;
                group = 0;
            } else if total == 0
                && group == 0
                && w.get(i + 1) == Some(&"mil")
                && money::parse(w[i]).is_some()
            {
                group = money::parse(w[i]).unwrap_or(0);
            } else if w[i] == "e" && w.get(i + 1).is_some_and(|n| word_value(n).is_some()) {
                // conector: "vinte e cinco", mas não "vinte reais e cinquenta"
            } else {
                break;
            }
            i += 1;
        }
        let cents = total + group;
        out.push(if cents % 100 == 0 {
            (cents / 100).to_string()
        } else {
            money::input(cents)
        });
    }
    out.join(" ")
}

macro_rules! re {
    ($name:ident, $p:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($p).expect("regex fixa válida"));
    };
}
re!(
    CENTS,
    r"(\d+(?:\.\d{3})*) (?:reais|real) e (\d{1,2}) centavos?"
);
re!(ONLY_CENTS, r"\b(\d{1,2}) centavos?");
re!(SLASH_DATE, r"\b(\d{1,2})/(\d{1,2})(?:/(\d{2,4}))?\b");
re!(
    NAMED_DATE,
    r"\b(?:dia )?(\d{1,2}) de (janeiro|fevereiro|marco|abril|maio|junho|julho|agosto|setembro|outubro|novembro|dezembro)(?: de (\d{4}))?\b"
);
re!(DAY, r"\bdia (\d{1,2})\b");
re!(
    INSTALLMENTS,
    r"\b(?:parcelad[oa] )?(?:em |de )?(\d{1,2}) ?(?:x|vezes|parcelas)\b"
);
re!(AMOUNT, r"(?:r\$ ?)?\b\d+(?:[.,]\d+)*\b");
re!(
    NINETY_NINE,
    r"\b(?:de|do|no|na|com|pelo) 99( reais| real| conto|[,.]\d)?\b"
);
re!(
    MONTH_REF,
    r"\b(janeiro|fevereiro|marco|abril|maio|junho|julho|agosto|setembro|outubro|novembro|dezembro)(?: (?:de )?(\d{4}))?\b"
);

fn month_index(name: &str) -> u32 {
    [
        "janeiro",
        "fevereiro",
        "marco",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ]
    .iter()
    .position(|m| *m == name)
    .map_or(1, |p| p as u32 + 1)
}

/// Extrai a data e devolve o texto sem ela.
pub fn extract_date(text: &str, today: NaiveDate, future: bool) -> (Option<NaiveDate>, String) {
    let cut = |m: regex::Match<'_>| {
        format!("{} {}", &text[..m.start()], &text[m.end()..])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (word, back) in [("anteontem", 2), ("ontem", 1), ("hoje", 0), ("amanha", -1)] {
        if let Some(m) = Regex::new(&format!(r"\b{word}\b"))
            .ok()
            .and_then(|r| r.find(text))
        {
            return (Some(today - Duration::days(back)), cut(m));
        }
    }
    let num = |s: &str| s.parse::<u32>().unwrap_or(0);
    let with_year = |day: u32, month: u32, year: Option<&str>| {
        let y = year.map(|y| {
            if y.len() == 2 {
                2000 + y.parse::<i32>().unwrap_or(0)
            } else {
                y.parse().unwrap_or(0)
            }
        });
        let d = NaiveDate::from_ymd_opt(y.unwrap_or(today.year()), month, day)?;
        // Sem ano, um gasto nunca fica no futuro.
        Some(if y.is_none() && !future && d > today {
            dates::add_months(d, -12)
        } else {
            d
        })
    };
    if let Some(c) = SLASH_DATE.captures(text) {
        if let Some(d) = with_year(num(&c[1]), num(&c[2]), c.get(3).map(|m| m.as_str())) {
            return (Some(d), cut(c.get(0).expect("grupo 0")));
        }
    }
    if let Some(c) = NAMED_DATE.captures(text) {
        if let Some(d) = with_year(num(&c[1]), month_index(&c[2]), c.get(3).map(|m| m.as_str())) {
            return (Some(d), cut(c.get(0).expect("grupo 0")));
        }
    }
    if let Some(c) = DAY.captures(text) {
        let day = num(&c[1]);
        if (1..=31).contains(&day) {
            let mut d = dates::day_in_month(today, day);
            if future && d < today {
                d = dates::day_in_month(dates::add_months(dates::month_start(today), 1), day);
            } else if !future && d > today {
                d = dates::day_in_month(dates::add_months(dates::month_start(today), -1), day);
            }
            return (Some(d), cut(c.get(0).expect("grupo 0")));
        }
    }
    (None, text.to_string())
}

fn prepare(text: &str) -> String {
    let t = words_to_numbers(&normalize(text).replace('?', " ?"));
    let t = CENTS.replace_all(&t, |c: &regex::Captures<'_>| {
        format!("{},{:0>2} reais", &c[1], &c[2])
    });
    ONLY_CENTS
        .replace_all(&t, |c: &regex::Captures<'_>| {
            format!("0,{:0>2} reais", &c[1])
        })
        .into_owned()
}

/// Valores distintos encontrados no texto (já sem datas e parcelas).
pub fn amounts(text: &str) -> Vec<i64> {
    let mut v: Vec<i64> = AMOUNT
        .find_iter(text)
        .filter_map(|m| money::parse(&m.as_str().replace("r$", "")))
        .filter(|v| *v > 0)
        .collect();
    v.dedup();
    v
}

pub fn parse_amount(text: &str) -> Option<i64> {
    let a = amounts(&prepare(text));
    (a.len() == 1).then(|| a[0])
}

fn has(text: &str, phrase: &str) -> bool {
    format!(" {text} ").contains(&format!(" {phrase} "))
}
fn has_any(text: &str, list: &[&str]) -> bool {
    list.iter().any(|p| has(text, p))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pay {
    Method(&'static str),
    /// "cartão" sem dizer se crédito ou débito.
    Card,
    /// Voucher; `Some("vr"|"va")` quando identificado.
    Voucher(Option<&'static str>),
}

/// Forma de pagamento e texto sem as expressões de pagamento.
pub fn payment(text: &str) -> (Option<Pay>, String) {
    const RULES: &[(&str, u8)] = &[
        ("cartao de credito", 1),
        ("cartao de debito", 2),
        ("vale refeicao", 3),
        ("vale alimentacao", 4),
        ("credito", 1),
        ("debito", 2),
        ("pix", 5),
        ("vr", 3),
        ("va", 4),
        ("voucher", 6),
        ("vale", 6),
        ("dinheiro", 7),
        ("especie", 7),
        ("boleto", 8),
        ("transferencia", 9),
        ("ted", 9),
        ("cartao", 10),
    ];
    let mut rest = format!(" {text} ");
    let mut found = None;
    for (phrase, code) in RULES {
        let needle = format!(" {phrase} ");
        if rest.contains(&needle) {
            rest = rest.replace(&needle, " ");
            found.get_or_insert(match code {
                1 => Pay::Method("credito"),
                2 => Pay::Method("debito"),
                3 => Pay::Voucher(Some("vr")),
                4 => Pay::Voucher(Some("va")),
                5 => Pay::Method("pix"),
                6 => Pay::Voucher(None),
                7 => Pay::Method("dinheiro"),
                8 => Pay::Method("boleto"),
                9 => Pay::Method("transferencia"),
                _ => Pay::Card,
            });
        }
    }
    (found, rest.trim().to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub enum CategoryMatch {
    None,
    One {
        id: Uuid,
        name: String,
        term: String,
        income: bool,
    },
    Many(Vec<(Uuid, String)>),
}

/// A expressão mais específica vence; empate entre categorias diferentes gera pergunta.
pub fn category(text: &str, dict: &[Term], income: Option<bool>) -> CategoryMatch {
    let mut hits: Vec<&Term> = dict
        .iter()
        .filter(|t| income.is_none_or(|i| i == t.income) && has(text, &t.term))
        .collect();
    if hits.iter().any(|t| t.custom) {
        hits.retain(|t| t.custom);
    }
    let words = |t: &Term| t.term.split(' ').count();
    let best = hits.iter().map(|t| words(t)).max().unwrap_or(0);
    hits.retain(|t| words(t) == best);
    let mut cats: Vec<(Uuid, String)> = hits.iter().map(|t| (t.category, t.name.clone())).collect();
    cats.sort();
    cats.dedup();
    match cats.len() {
        0 => CategoryMatch::None,
        1 => CategoryMatch::One {
            id: hits[0].category,
            name: hits[0].name.clone(),
            term: hits[0].term.clone(),
            income: hits[0].income,
        },
        _ => CategoryMatch::Many(cats),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum QueryKind {
    Balance,
    Spent {
        category: Option<(Uuid, String)>,
        family: bool,
    },
    Payables,
    Recent,
    CardSpend,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub income: bool,
    pub amount: Option<i64>,
    pub category: CategoryMatch,
    pub payment: Option<Pay>,
    pub date: Option<NaiveDate>,
    pub planned: bool,
    pub installments: Option<u32>,
    pub parceled: bool,
    pub family: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    Cancel,
    Help,
    Link {
        path: &'static str,
        query: Vec<(&'static str, String)>,
    },
    Query {
        kind: QueryKind,
        month: NaiveDate,
    },
    Entry(Entry),
    Unknown,
}

fn month_ref(text: &str, today: NaiveDate) -> NaiveDate {
    let current = dates::month_start(today);
    if has_any(text, &["mes passado", "ultimo mes"]) {
        return dates::add_months(current, -1);
    }
    match MONTH_REF.captures(text) {
        Some(c) => {
            let m = month_index(&c[1]);
            let year =
                c.get(2)
                    .and_then(|y| y.as_str().parse().ok())
                    .unwrap_or(if m > today.month() {
                        today.year() - 1
                    } else {
                        today.year()
                    });
            NaiveDate::from_ymd_opt(year, m, 1).unwrap_or(current)
        }
        None => current,
    }
}

const PAGES: &[(&[&str], &str)] = &[
    (&["dashboard", "painel", "inicio"], "/dashboard"),
    (&["orcamento"], "/budget"),
    (&["cartoes"], "/cards"),
    (&["configuracoes", "ajustes"], "/settings"),
    (&["metas"], "/goals"),
    (&["lancamentos", "extrato"], "/transactions"),
    (&["despesas"], "/expenses"),
    (&["receitas"], "/income"),
];

pub fn parse(text: &str, today: NaiveDate, dict: &[Term]) -> Intent {
    let t = prepare(text);
    let bare = t.replace('?', "").trim().to_string();
    // 1. Comandos globais.
    if matches!(bare.as_str(), "cancelar" | "cancela" | "sair" | "parar") {
        return Intent::Cancel;
    }
    if matches!(
        bare.as_str(),
        "ajuda" | "menu" | "oi" | "ola" | "bom dia" | "boa tarde" | "boa noite" | "help" | "opcoes"
    ) {
        return Intent::Help;
    }
    // 2. Navegação explícita.
    if has(&bare, "relatorio") {
        let month = month_ref(&bare, today);
        let mut query = vec![("month", dates::month_key(month))];
        if let CategoryMatch::One { id, .. } = category(&bare, dict, None) {
            query.push(("category", id.to_string()));
        }
        return Intent::Link {
            path: "/reports",
            query,
        };
    }
    let trimmed = [
        "link do ", "link da ", "abrir ", "ver ", "mostrar ", "mostra ", "o ", "a ", "os ", "as ",
        "meu ", "minha ", "meus ", "minhas ",
    ]
    .iter()
    .fold(bare.clone(), |s, p| {
        s.strip_prefix(p).map(str::to_string).unwrap_or(s)
    });
    if let Some((_, path)) = PAGES
        .iter()
        .find(|(names, _)| names.contains(&trimmed.as_str()))
    {
        return Intent::Link {
            path,
            query: vec![],
        };
    }
    // 3. Consultas. Uma pergunta nunca abre despesa.
    let question = t.contains('?')
        || has_any(
            &bare,
            &["quanto", "quais", "qual", "como esta", "como estao"],
        );
    let month = month_ref(&bare, today);
    let query = |kind| Intent::Query { kind, month };
    if has_any(
        &bare,
        &[
            "contas a pagar",
            "a pagar",
            "o que vence",
            "contas pendentes",
        ],
    ) && amounts(&bare).is_empty()
    {
        return query(QueryKind::Payables);
    }
    if has_any(
        &bare,
        &["ultimos gastos", "ultimas despesas", "ultimos lancamentos"],
    ) {
        return query(QueryKind::Recent);
    }
    if has_any(
        &bare,
        &["gastos no cartao", "gastos do cartao", "fatura", "faturas"],
    ) && (question || amounts(&bare).is_empty())
    {
        return query(QueryKind::CardSpend);
    }
    if has_any(&bare, &["saldo", "resumo", "comprometimento"]) {
        return query(QueryKind::Balance);
    }
    if question || has_any(&bare, &["total de gastos", "total gasto"]) {
        if has_any(
            &bare,
            &[
                "gastei", "gastamos", "gasto", "gastos", "paguei", "pagamos", "despesa",
                "despesas", "foi",
            ],
        ) {
            let (_, rest) = payment(&bare);
            let category = match category(&rest, dict, Some(false)) {
                CategoryMatch::One { id, name, .. } => Some((id, name)),
                _ => None,
            };
            let family = !has_any(&bare, &["gastei", "paguei", "eu", "meus", "minhas"]);
            return query(QueryKind::Spent { category, family });
        }
        return Intent::Unknown;
    }
    // 4. Criação.
    parse_entry(&bare, today, dict)
}

fn parse_entry(t: &str, today: NaiveDate, dict: &[Term]) -> Intent {
    let income_verb = has_any(
        t,
        &[
            "recebi",
            "recebemos",
            "ganhei",
            "ganhamos",
            "entrou",
            "caiu",
            "vou receber",
            "a receber",
        ],
    );
    let expense_verb = has_any(
        t,
        &[
            "gastei",
            "gastamos",
            "paguei",
            "pagamos",
            "comprei",
            "compramos",
            "torrei",
            "abasteci",
            "abastecemos",
            "vou pagar",
            "preciso pagar",
            "despesa",
        ],
    );
    let planned = has_any(
        t,
        &[
            "vence",
            "vencimento",
            "a pagar",
            "vou pagar",
            "preciso pagar",
            "vou receber",
            "a receber",
        ],
    );
    let parceled = has_any(t, &["parcelado", "parcelada", "parcelei", "parcelas"]);
    let mut rest = t.to_string();
    let installments = INSTALLMENTS.captures(&rest).map(|c| {
        (
            c.get(0).expect("grupo 0").range(),
            c[1].parse::<u32>().unwrap_or(1),
        )
    });
    let installments = installments.map(|(range, n)| {
        rest.replace_range(range, " ");
        n
    });
    let (date, mut rest) = extract_date(
        rest.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
        today,
        planned,
    );
    // "99" como aplicativo de transporte, nunca "99 reais".
    let mut app99 = false;
    if let Some(c) = NINETY_NINE.captures(&rest) {
        if c.get(1).is_none() && amounts(&rest).len() > 1 {
            let range = c.get(0).expect("grupo 0").range();
            rest.replace_range(range, " transporte ");
            app99 = true;
        }
    }
    let (pay, rest) = payment(
        rest.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
    );
    let values = amounts(&rest);
    let hint = if income_verb {
        Some(true)
    } else if expense_verb || app99 {
        Some(false)
    } else {
        None
    };
    let cat = category(&rest, dict, hint);
    let income = income_verb || matches!(cat, CategoryMatch::One { income: true, .. });
    let has_cat = !matches!(cat, CategoryMatch::None);
    if !(income_verb || expense_verb || (has_cat && (!values.is_empty() || pay.is_some()))) {
        return Intent::Unknown;
    }
    Intent::Entry(Entry {
        income,
        amount: (values.len() == 1).then(|| values[0]),
        category: cat,
        payment: pay,
        date,
        planned,
        installments,
        parceled,
        family: has_any(
            t,
            &[
                "nos",
                "gastamos",
                "pagamos",
                "compramos",
                "recebemos",
                "ganhamos",
                "abastecemos",
                "a gente",
                "da casa",
                "familia",
            ],
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict() -> Vec<Term> {
        let cats: Vec<(Uuid, String, bool)> = crate::household::EXPENSE_CATEGORIES
            .iter()
            .map(|c| (Uuid::new_v4(), c.to_string(), false))
            .chain(
                crate::household::INCOME_CATEGORIES
                    .iter()
                    .map(|c| (Uuid::new_v4(), c.to_string(), true)),
            )
            .collect();
        dictionary(&cats, &[])
    }
    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 26).unwrap()
    }
    fn entry(s: &str) -> Entry {
        match parse(s, today(), &dict()) {
            Intent::Entry(e) => e,
            other => panic!("{s}: {other:?}"),
        }
    }
    fn cat(e: &Entry) -> &str {
        match &e.category {
            CategoryMatch::One { name, .. } => name,
            _ => "?",
        }
    }

    #[test]
    fn numbers_in_words() {
        assert_eq!(words_to_numbers("duzentos e oitenta reais"), "280 reais");
        assert_eq!(parse_amount("vinte reais e cinquenta centavos"), Some(2050));
        assert_eq!(parse_amount("R$ 1.250,90"), Some(125090));
        assert_eq!(parse_amount("250.00"), Some(25000));
        assert_eq!(parse_amount("5 mil"), Some(500000));
        assert_eq!(parse_amount("dois mil e quinhentos"), Some(250000));
        assert_eq!(parse_amount("1,5 mil"), Some(150000));
        assert_eq!(parse_amount("mil e duzentos"), Some(120000));
    }

    #[test]
    fn required_examples_creation() {
        let e = entry("Gastei 250 reais de gasolina no Pix");
        assert_eq!(
            (e.amount, cat(&e), e.payment.clone(), e.family),
            (Some(25000), "gasolina", Some(Pay::Method("pix")), false)
        );
        let e = entry("supermercado 380");
        assert_eq!(
            (e.amount, cat(&e), e.payment.clone()),
            (Some(38000), "supermercado", None)
        );
        let e = entry("Ontem abasteci o carro e gastei duzentos e oitenta reais no crédito");
        assert_eq!(
            (e.amount, cat(&e), e.payment.clone()),
            (Some(28000), "gasolina", Some(Pay::Method("credito")))
        );
        assert_eq!(e.date, NaiveDate::from_ymd_opt(2026, 12, 25));
        let e = entry("Recebi 5 mil de salário");
        assert_eq!(
            (e.income, e.amount, cat(&e)),
            (true, Some(500000), "salário")
        );
    }

    #[test]
    fn required_examples_queries_and_links() {
        let d = dict();
        let q = |s| parse(s, today(), &d);
        assert!(
            matches!(q("Quanto gastei de gasolina em novembro de 2025?"),
            Intent::Query { kind: QueryKind::Spent { category: Some((_, n)), family: false }, month } if n == "gasolina" && month == NaiveDate::from_ymd_opt(2025, 11, 1).unwrap())
        );
        assert!(
            matches!(q("Quanto gastamos no supermercado?"), Intent::Query { kind: QueryKind::Spent { family: true, .. }, month } if month == dates::month_start(today()))
        );
        for s in ["Saldo", "resumo", "comprometimento"] {
            assert!(
                matches!(
                    q(s),
                    Intent::Query {
                        kind: QueryKind::Balance,
                        ..
                    }
                ),
                "{s}"
            );
        }
        assert!(matches!(
            q("Contas a pagar"),
            Intent::Query {
                kind: QueryKind::Payables,
                ..
            }
        ));
        assert!(matches!(
            q("últimos gastos"),
            Intent::Query {
                kind: QueryKind::Recent,
                ..
            }
        ));
        assert!(matches!(
            q("gastos no cartão"),
            Intent::Query {
                kind: QueryKind::CardSpend,
                ..
            }
        ));
        assert!(matches!(
            q("Dashboard"),
            Intent::Link {
                path: "/dashboard",
                ..
            }
        ));
        assert!(matches!(
            q("painel"),
            Intent::Link {
                path: "/dashboard",
                ..
            }
        ));
        assert!(
            matches!(q("Relatório de gasolina deste mês"), Intent::Link { path: "/reports", query } if query.len() == 2 && query[0].1 == "2026-12")
        );
        assert_eq!(q("Menu"), Intent::Help);
        assert_eq!(q("ajuda"), Intent::Help);
        assert_eq!(q("Cancelar"), Intent::Cancel);
        assert_eq!(q("bla bla"), Intent::Unknown);
    }

    #[test]
    fn equivalent_phrases_give_the_same_draft() {
        let key = |s: &str| {
            let e = entry(s);
            (e.amount, cat(&e).to_string(), e.payment.clone())
        };
        let base = key("gastei 250 reais no supermercado no pix");
        for s in [
            "mercado 250 pix",
            "gastei duzentos e cinquenta reais no mercado via pix",
            "paguei R$ 250,00 de supermercado no Pix",
        ] {
            assert_eq!(key(s), base, "{s}");
        }
    }

    #[test]
    fn traps() {
        let e = entry("gastei 99 reais no lanche");
        assert_eq!((e.amount, cat(&e)), (Some(9900), "lanche"));
        let e = entry("paguei 23 no 99");
        assert_eq!((e.amount, cat(&e)), (Some(2300), "transporte"));
        let e = entry("comprei 600 no mercado em 3x no crédito dia 15");
        assert_eq!(
            (e.amount, e.installments, e.date),
            (Some(60000), Some(3), NaiveDate::from_ymd_opt(2026, 12, 15))
        );
        assert_eq!(entry("gastei 40 no mercado 20/12").amount, Some(4000));
        assert!(matches!(
            entry("gastei 30 no almoço do mercado").category,
            CategoryMatch::Many(_)
        ));
        assert!(entry("gastamos 80 de luz no boleto").family);
        assert_eq!(cat(&entry("paguei a CPFL 180 no pix")), "luz");
        assert_eq!(
            entry("almoço 35 no VR").payment,
            Some(Pay::Voucher(Some("vr")))
        );
        assert_eq!(entry("gastei no mercado").amount, None);
        assert_eq!(
            entry("anteontem gastei 10 de lanche").date,
            NaiveDate::from_ymd_opt(2026, 12, 24)
        );
    }

    /// Saídas típicas de ASR (pontuação, "R$", números por extenso).
    #[test]
    fn transcription_variants_keep_intent_and_amount() {
        let d = dict();
        for text in ["Saldo", "Saldo!", "Saldo.", "Qual é o meu saldo?"] {
            assert!(
                matches!(
                    parse(text, today(), &d),
                    Intent::Query {
                        kind: QueryKind::Balance,
                        ..
                    }
                ),
                "{text}"
            );
        }
        for (text, cents, income) in [
            ("Gastei 150 reais no supermercado com o Pix", 15000, false),
            ("Gastei R$ 150 no supermercado com o Pix.", 15000, false),
            ("Gastei vinte reais e cinquenta centavos.", 2050, false),
            ("Gastei R$ 1.250,90.", 125090, false),
            ("Gastei dois mil e quinhentos reais", 250000, false),
            ("Recebi cinco mil de salário.", 500000, true),
        ] {
            let e = entry(text);
            assert_eq!((e.amount, e.income), (Some(cents), income), "{text}");
        }
        assert_eq!(entry("Gastei no supermercado.").amount, None);
        assert_eq!(parse("Cancelar.", today(), &d), Intent::Cancel);
    }
}
