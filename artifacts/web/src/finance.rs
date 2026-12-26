//! Regras de cálculo compartilhadas pela web, pelo agente e pelos jobs.
use crate::{dates, error::Result};
use chrono::NaiveDate;
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    pub opening: i64,
    pub received: i64,
    pub paid: i64,
    pub pending_income: i64,
    pub pending_expense: i64,
    pub overdue: i64,
}

impl Totals {
    pub fn result(&self) -> i64 {
        self.received - self.paid
    }
    pub fn realized(&self) -> i64 {
        self.opening + self.result()
    }
    pub fn projected(&self) -> i64 {
        self.realized() + self.pending_income - self.pending_expense - self.overdue
    }
    /// (numerador, denominador) do comprometimento realizado.
    pub fn committed(&self) -> (i64, i64) {
        (self.paid, self.received)
    }
    pub fn committed_projected(&self) -> (i64, i64) {
        (
            self.paid + self.pending_expense + self.overdue,
            self.received + self.pending_income,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Band {
    Comfortable,
    Attention,
    Alert,
    Critical,
    Deficit,
}

impl Band {
    pub fn label(self) -> &'static str {
        match self {
            Band::Comfortable => "confortável",
            Band::Attention => "atenção",
            Band::Alert => "alerta",
            Band::Critical => "crítico",
            Band::Deficit => "déficit",
        }
    }
    pub fn class(self) -> &'static str {
        match self {
            Band::Comfortable => "ok",
            Band::Attention => "attention",
            Band::Alert => "alert",
            Band::Critical => "critical",
            Band::Deficit => "deficit",
        }
    }
}

/// Classifica sem arredondar (multiplicação cruzada). `limits` = [confortável, atenção, alerta, crítico] em %.
pub fn band(num: i64, den: i64, limits: [i32; 4]) -> Option<Band> {
    if den <= 0 {
        return None;
    }
    let lhs = i128::from(num) * 100;
    let at = |p: i32| i128::from(den) * i128::from(p);
    Some(if lhs <= at(limits[0]) {
        Band::Comfortable
    } else if lhs <= at(limits[1]) {
        Band::Attention
    } else if lhs <= at(limits[2]) {
        Band::Alert
    } else if lhs <= at(limits[3]) {
        Band::Critical
    } else {
        Band::Deficit
    })
}

/// Totais de caixa do mês. Atrasados anteriores só entram no mês corrente.
pub async fn month_totals(
    conn: &mut PgConnection,
    household: Uuid,
    month: NaiveDate,
    today: NaiveDate,
) -> Result<Totals> {
    let start = dates::month_start(month);
    let end = dates::month_end(month);
    let row: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "WITH t AS (
           SELECT t.kind, t.status, t.amount_cents a, t.settled_on s, COALESCE(t.due_date, t.ref_date) d
           FROM transactions t JOIN wallets w ON w.id = t.wallet_id AND w.household_id = t.household_id
           WHERE t.household_id = $1 AND t.deleted_at IS NULL AND t.status <> 'cancelled' AND t.kind <> 'transfer' AND w.kind = 'cash')
         SELECT
           (SELECT COALESCE(SUM(opening_cents),0)::bigint FROM wallets WHERE household_id = $1 AND kind = 'cash')
             + COALESCE(SUM(CASE WHEN status='settled' AND s < $2 THEN CASE kind WHEN 'income' THEN a ELSE -a END END),0)::bigint,
           COALESCE(SUM(a) FILTER (WHERE kind='income' AND status='settled' AND s BETWEEN $2 AND $3),0)::bigint,
           COALESCE(SUM(a) FILTER (WHERE kind='expense' AND status='settled' AND s BETWEEN $2 AND $3),0)::bigint,
           COALESCE(SUM(a) FILTER (WHERE kind='income' AND status='planned' AND d BETWEEN $2 AND $3),0)::bigint,
           COALESCE(SUM(a) FILTER (WHERE kind='expense' AND status='planned' AND d BETWEEN $2 AND $3),0)::bigint,
           COALESCE(SUM(a) FILTER (WHERE kind='expense' AND status='planned' AND d < $2 AND $4),0)::bigint
         FROM t",
    )
    .bind(household)
    .bind(start)
    .bind(end)
    .bind(start == dates::month_start(today))
    .fetch_one(conn)
    .await?;
    Ok(Totals {
        opening: row.0,
        received: row.1,
        paid: row.2,
        pending_income: row.3,
        pending_expense: row.4,
        overdue: row.5,
    })
}

/// Saldos das carteiras de benefício (VR/VA), fora do caixa.
pub async fn benefit_balances(
    conn: &mut PgConnection,
    household: Uuid,
) -> Result<Vec<(String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT w.name, (w.opening_cents + COALESCE(SUM(CASE t.kind WHEN 'income' THEN t.amount_cents ELSE -t.amount_cents END),0))::bigint
         FROM wallets w LEFT JOIN transactions t ON t.wallet_id = w.id AND t.status='settled' AND t.deleted_at IS NULL AND t.kind <> 'transfer'
         WHERE w.household_id = $1 AND w.kind <> 'cash' GROUP BY w.id ORDER BY w.name",
    )
    .bind(household)
    .fetch_all(conn)
    .await?)
}

/// Despesas pagas em dinheiro no mês, por categoria (mesma base do cartão "pagas").
pub async fn paid_by_category(
    conn: &mut PgConnection,
    household: Uuid,
    month: NaiveDate,
) -> Result<Vec<(Uuid, String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT c.id, c.name, SUM(t.amount_cents)::bigint total FROM transactions t
         JOIN categories c ON c.id = t.category_id JOIN wallets w ON w.id = t.wallet_id
         WHERE t.household_id=$1 AND t.deleted_at IS NULL AND t.kind='expense' AND t.status='settled' AND w.kind='cash'
           AND t.settled_on BETWEEN $2 AND $3 GROUP BY c.id ORDER BY total DESC",
    )
    .bind(household)
    .bind(dates::month_start(month))
    .bind(dates::month_end(month))
    .fetch_all(conn)
    .await?)
}

/// (mês, recebidas, pagas) dos 12 meses terminados em `month`.
pub async fn evolution(
    conn: &mut PgConnection,
    household: Uuid,
    month: NaiveDate,
) -> Result<Vec<(NaiveDate, i64, i64)>> {
    let end = dates::month_end(month);
    let start = dates::add_months(dates::month_start(month), -11);
    let rows: Vec<(NaiveDate, i64, i64)> = sqlx::query_as(
        "SELECT date_trunc('month', t.settled_on)::date,
           COALESCE(SUM(t.amount_cents) FILTER (WHERE t.kind='income'),0)::bigint,
           COALESCE(SUM(t.amount_cents) FILTER (WHERE t.kind='expense'),0)::bigint
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id
         WHERE t.household_id=$1 AND t.deleted_at IS NULL AND t.status='settled' AND w.kind='cash' AND t.settled_on BETWEEN $2 AND $3
         GROUP BY 1",
    )
    .bind(household)
    .bind(start)
    .bind(end)
    .fetch_all(conn)
    .await?;
    Ok((0..12)
        .map(|i| {
            let m = dates::add_months(start, i);
            let found = rows.iter().find(|r| r.0 == m);
            (m, found.map_or(0, |r| r.1), found.map_or(0, |r| r.2))
        })
        .collect())
}

/// Variação percentual contra o mês anterior.
pub fn variation(current: i64, previous: i64) -> String {
    match crate::money::percent(current - previous, previous) {
        Some(p) if current >= previous => format!("+{p} em relação ao mês anterior"),
        Some(p) => format!("{p} em relação ao mês anterior"),
        None => "Sem base de comparação".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acceptance_scenario() {
        let t = Totals {
            received: 1_500_000,
            paid: 700_000,
            pending_expense: 350_000,
            ..Default::default()
        };
        assert_eq!((t.realized(), t.projected()), (800_000, 450_000));
        assert_eq!(t.committed(), (700_000, 1_500_000));
        assert_eq!(t.committed_projected(), (1_050_000, 1_500_000));
        let paid = Totals {
            paid: 1_050_000,
            pending_expense: 0,
            ..t
        };
        assert_eq!((paid.realized(), paid.projected()), (450_000, 450_000));
    }
    #[test]
    fn bands_do_not_round() {
        let l = [60, 80, 95, 100];
        assert_eq!(band(60_000, 100_000, l), Some(Band::Comfortable));
        assert_eq!(band(60_001, 100_000, l), Some(Band::Attention));
        assert_eq!(band(95_001, 100_000, l), Some(Band::Critical));
        assert_eq!(band(100_000, 100_000, l), Some(Band::Critical));
        assert_eq!(band(100_001, 100_000, l), Some(Band::Deficit));
        assert_eq!(band(1, 0, l), None);
        assert_eq!(variation(100, 0), "Sem base de comparação");
    }
}
