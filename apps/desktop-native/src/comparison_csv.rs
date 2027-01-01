//! Strict clipboard interchange for actual manually recorded observations.
//! This deliberately does not implement general CSV or spreadsheet formulae.
use crate::ping_compare::{self, Stats};

pub const HEADER: &str = "direct_before_ms,tunnel_ms,direct_after_ms";
pub const MAX_BYTES: usize = 2048;

pub struct ReviewedCsv {
    pub rounds: [String; 3],
    pub stats: [Stats; 3],
}

pub fn blank_template() -> String {
    format!("{HEADER}\n{}", ",,\n".repeat(10))
}

pub fn review(raw: &str) -> Result<ReviewedCsv, &'static str> {
    if raw.len() > MAX_BYTES {
        return Err("CSV exceeds the 2 KiB limit.");
    }
    if !raw.is_ascii() {
        return Err("Use plain ASCII CSV without a byte-order mark.");
    }
    let mut lines = raw.lines();
    if lines.next() != Some(HEADER) {
        return Err("Use the exact three-column CSV template header.");
    }
    let mut columns: [Vec<String>; 3] = Default::default();
    for (index, line) in lines.enumerate() {
        if index >= 60 {
            return Err("Enter 10–60 complete data rows.");
        }
        let mut fields = line.split(',');
        for column in &mut columns {
            let field = fields
                .next()
                .ok_or("Each row must contain three readings.")?;
            if field.is_empty() || field.len() > 5 || !field.bytes().all(|b| b.is_ascii_digit()) {
                return Err("Use three plain integer readings per row, no formulas or quotes.");
            }
            column.push(ping_compare::parse_reading(field)?.to_string());
        }
        if fields.next().is_some() {
            return Err("Each row must contain exactly three readings.");
        }
    }
    let rounds = columns.map(|col| col.join(" "));
    let stats = [
        ping_compare::stats(&rounds[0])?,
        ping_compare::stats(&rounds[1])?,
        ping_compare::stats(&rounds[2])?,
    ];
    Ok(ReviewedCsv { rounds, stats })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(row: &str, count: usize) -> String {
        format!("{HEADER}\n{}", format!("{row}\n").repeat(count))
    }
    #[test]
    fn blank_template_requires_real_observations() {
        let template = blank_template();
        assert_eq!(template.lines().count(), 11);
        assert!(template.lines().skip(1).all(|line| line == ",,"));
        assert!(review(&template).is_err());
    }
    #[test]
    fn exact_valid_boundary_rounds_and_crlf() {
        for n in [10, 60] {
            let raw = fixture("10000,1,00082", n);
            for raw in [
                raw.clone(),
                raw.replace('\n', "\r\n"),
                raw.trim_end().into(),
            ] {
                let result = review(&raw).unwrap();
                assert_eq!(result.rounds[2], ["82"].repeat(n).join(" "));
                assert_eq!(result.stats.map(|s| s.count), [n; 3]);
                assert_eq!(result.stats.map(|s| s.p95_ms), [10000, 1, 82]);
            }
        }
    }
    #[test]
    fn rejects_malformed_unequal_formula_and_metadata() {
        for row in [
            "80,60",
            "80,60,",
            "80,60,82,99",
            "",
            "80,=1+2,82",
            "80,+60,82",
            "80,-60,82",
            "80,6e1,82",
            "80, 60,82",
            "80,\"60\",82",
            "80,0,82",
            "80,10001,82",
            "80,６０,82",
            "80,60,82\rsecret",
            HEADER,
        ] {
            // Append one malformed row to an otherwise complete input.
            let raw = format!("{}{row}\n", fixture("80,60,82", 10));
            assert!(
                review(&raw).is_err(),
                "unexpected acceptance of malformed row"
            );
        }
        for n in [0, 9, 61] {
            assert!(review(&fixture("80,60,82", n)).is_err());
        }
        assert!(review(&format!("\u{feff}{}", fixture("80,60,82", 10))).is_err());
        assert!(review(&"x".repeat(MAX_BYTES + 1)).is_err());
        assert!(review(&fixture("80,60,82", 10).replace(HEADER, "before,tunnel,after")).is_err());
    }
}
