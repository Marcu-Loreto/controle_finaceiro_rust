//! Dinheiro sempre em centavos inteiros (i64).

/// "R$ 1.250,90", "-R$ 0,05"
pub fn brl(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    format!("{sign}R$ {}", plain(cents.unsigned_abs()))
}

fn plain(v: u64) -> String {
    let int = (v / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(c);
    }
    format!("{grouped},{:02}", v % 100)
}

/// Valor para campo de formulário e exportação: "1250,90".
pub fn input(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let v = cents.unsigned_abs();
    format!("{sign}{},{:02}", v / 100, v % 100)
}

/// Maior valor aceito: R$ 1.000.000.000,00 (o mesmo limite do banco).
pub const MAX_CENTS: i64 = 100_000_000_000;

/// Aceita "250", "250.00", "1.250,90", "R$ 1.250,90", "1250,9". Nunca usa ponto flutuante.
pub fn parse(text: &str) -> Option<i64> {
    let s: String = text
        .trim()
        .trim_start_matches("R$")
        .trim_start_matches("r$")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if s.is_empty()
        || !s
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        return None;
    }
    let (int, dec) = if let Some((i, d)) = s.rsplit_once(',') {
        if i.contains(',') {
            return None;
        }
        (i.to_string(), d.to_string())
    } else {
        match s.rsplit_once('.') {
            // ponto com 1 ou 2 dígitos finais é decimal; com 3 é separador de milhar
            Some((i, d)) if d.len() < 3 && !i.contains('.') => (i.to_string(), d.to_string()),
            _ => (s.clone(), String::new()),
        }
    };
    if dec.len() > 2 || !dec.chars().all(|c| c.is_ascii_digit()) || int.is_empty() {
        return None;
    }
    if int.contains('.') {
        let mut parts = int.split('.');
        let head = parts.next()?;
        if head.is_empty() || head.len() > 3 || parts.any(|p| p.len() != 3) {
            return None;
        }
    }
    let int: i64 = int.replace('.', "").parse().ok()?;
    let dec: i64 = format!("{dec:0<2}").parse().ok()?;
    int.checked_mul(100)?
        .checked_add(dec)
        .filter(|v| *v <= MAX_CENTS)
}

/// Divide em parcelas cuja soma é exata; centavos excedentes vão às primeiras.
pub fn split(total: i64, n: u32) -> Vec<i64> {
    let n = i64::from(n.max(1));
    let (base, rem) = (total / n, total % n);
    (0..n).map(|i| base + i64::from(i < rem)).collect()
}

/// Percentual com 2 casas (arredondamento apenas na exibição): "46,67%".
pub fn percent(num: i64, den: i64) -> Option<String> {
    if den == 0 {
        return None;
    }
    let (num, den) = (i128::from(num), i128::from(den));
    let scaled = (num.abs() * 10_000 * 2 + den.abs()) / (den.abs() * 2);
    let sign = if (num < 0) != (den < 0) && scaled != 0 {
        "-"
    } else {
        ""
    };
    Some(format!("{sign}{},{:02}%", scaled / 100, scaled % 100))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_brazilian_formats() {
        assert_eq!(parse("250"), Some(25000));
        assert_eq!(parse("250.00"), Some(25000));
        assert_eq!(parse("R$ 1.250,90"), Some(125090));
        assert_eq!(parse("1.250"), Some(125000));
        assert_eq!(parse("0,5"), Some(50));
        assert_eq!(parse("1,2,3"), None);
        assert_eq!(parse("-3"), None);
        assert_eq!(parse("abc"), None);
    }
    #[test]
    fn formats() {
        assert_eq!(brl(125090), "R$ 1.250,90");
        assert_eq!(brl(-5), "-R$ 0,05");
        assert_eq!(percent(7000, 15000).as_deref(), Some("46,67%"));
        assert_eq!(percent(10500, 15000).as_deref(), Some("70,00%"));
        assert_eq!(percent(1, 0), None);
    }
    #[test]
    fn splits_exactly() {
        assert_eq!(split(10000, 3), vec![3334, 3333, 3333]);
        assert_eq!(split(5, 3), vec![2, 2, 1]);
        for n in 1..=48 {
            assert_eq!(split(100_003, n).iter().sum::<i64>(), 100_003);
        }
    }
}
