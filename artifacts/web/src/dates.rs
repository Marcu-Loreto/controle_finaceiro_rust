use chrono::{Datelike, Months, NaiveDate, Utc};
use chrono_tz::America::Sao_Paulo;

pub fn today() -> NaiveDate {
    Utc::now().with_timezone(&Sao_Paulo).date_naive()
}
pub fn month_start(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}
pub fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    let r = if n >= 0 {
        d.checked_add_months(Months::new(n as u32))
    } else {
        d.checked_sub_months(Months::new(n.unsigned_abs()))
    };
    r.unwrap_or(d)
}
pub fn month_end(d: NaiveDate) -> NaiveDate {
    add_months(month_start(d), 1).pred_opt().unwrap_or(d)
}
/// Dia inexistente vira o último dia do mês.
pub fn day_in_month(month: NaiveDate, day: u32) -> NaiveDate {
    month_start(month)
        .with_day(day.clamp(1, 31))
        .unwrap_or_else(|| month_end(month))
}
pub fn br(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}
pub fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}
pub fn month_key(d: NaiveDate) -> String {
    d.format("%Y-%m").to_string()
}
pub const MONTHS: [&str; 12] = [
    "janeiro",
    "fevereiro",
    "março",
    "abril",
    "maio",
    "junho",
    "julho",
    "agosto",
    "setembro",
    "outubro",
    "novembro",
    "dezembro",
];
pub fn month_name(d: NaiveDate) -> String {
    format!("{} de {}", MONTHS[d.month0() as usize], d.year())
}
/// Aceita "AAAA-MM-DD" (campo date) ou "DD/MM/AAAA".
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let d = NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(s.trim(), "%d/%m/%Y"))
        .ok()?;
    (2000..=2100).contains(&d.year()).then_some(d)
}
pub fn parse_month(s: &str) -> Option<NaiveDate> {
    parse_date(&format!("{}-01", s.trim()))
}

/// Ciclo da fatura para uma compra: (fechamento, vencimento).
/// Compras no dia do fechamento ou depois entram no ciclo seguinte.
pub fn invoice_cycle(
    purchase: NaiveDate,
    closing_day: u32,
    due_day: u32,
) -> (NaiveDate, NaiveDate) {
    let mut close_month = month_start(purchase);
    if purchase >= day_in_month(close_month, closing_day) {
        close_month = add_months(close_month, 1);
    }
    cycle_for_close_month(close_month, closing_day, due_day)
}
pub fn cycle_for_close_month(
    close_month: NaiveDate,
    closing_day: u32,
    due_day: u32,
) -> (NaiveDate, NaiveDate) {
    let closing = day_in_month(close_month, closing_day);
    let due_month = if due_day > closing_day {
        close_month
    } else {
        add_months(close_month, 1)
    };
    (closing, day_in_month(due_month, due_day))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }
    #[test]
    fn closing_boundaries_and_year_turn() {
        assert_eq!(
            invoice_cycle(d("2026-12-09"), 10, 17),
            (d("2026-12-10"), d("2026-12-17"))
        );
        assert_eq!(
            invoice_cycle(d("2026-12-10"), 10, 17),
            (d("2027-01-10"), d("2027-01-17"))
        );
        assert_eq!(
            invoice_cycle(d("2026-12-28"), 25, 5),
            (d("2027-01-25"), d("2027-02-05"))
        );
    }
    #[test]
    fn short_months() {
        assert_eq!(day_in_month(d("2027-02-01"), 31), d("2027-02-28"));
        assert_eq!(day_in_month(d("2028-02-01"), 30), d("2028-02-29"));
        assert_eq!(
            invoice_cycle(d("2027-02-27"), 30, 8),
            (d("2027-02-28"), d("2027-03-08"))
        );
        assert_eq!(
            invoice_cycle(d("2027-02-28"), 30, 8),
            (d("2027-03-30"), d("2027-04-08"))
        );
    }
}
