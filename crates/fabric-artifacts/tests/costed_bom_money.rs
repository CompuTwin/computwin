//! RT-ARCH-043: costed BOM money is exact decimal minor units with an explicit
//! currency exponent; no binary floating point or fixed two-decimal display.

use crate::support;

use fabric_artifacts::{generate_validated_costed_bom, BomLine, ResolvedCost};
use support::{mixed_media_fabric, trusted};

type Row = std::collections::BTreeMap<String, String>;

fn resolver(
    price: &'static str,
    currency: &'static str,
) -> impl Fn(&BomLine) -> anyhow::Result<ResolvedCost> {
    move |item: &BomLine| {
        Ok(ResolvedCost {
            part_key: Some(item.category.clone()),
            part_number: Some(item.category.clone()),
            unit_price: Some(support::price(price, currency)?),
            currency: currency.into(),
        })
    }
}

fn costed_rows(price: &'static str, currency: &'static str) -> anyhow::Result<Vec<Row>> {
    let view = trusted(mixed_media_fabric());
    let dir = tempfile::tempdir().unwrap();
    let summary = generate_validated_costed_bom(&view, resolver(price, currency), dir.path())?;
    Ok(support::csv_maps(&summary.path))
}

fn compute_row(rows: &[Row]) -> &Row {
    rows.iter()
        .find(|row| row["category"] == "compute")
        .expect("compute row")
}

fn grand_total(rows: &[Row]) -> &Row {
    rows.iter()
        .find(|row| row["price_status"] == "grand_total")
        .expect("grand total row")
}

#[test]
fn zero_exponent_currency_uses_whole_units() {
    let rows = costed_rows("1500", "JPY").unwrap();
    let compute = compute_row(&rows);
    assert_eq!(compute["unit_price"], "1500", "unit price");
    assert_eq!(compute["quantity"], "2", "quantity");
    assert_eq!(compute["line_total"], "3000", "line total");
}

#[test]
fn three_exponent_currency_keeps_all_minor_digits() {
    let rows = costed_rows("1.234", "BHD").unwrap();
    let compute = compute_row(&rows);
    assert_eq!(compute["unit_price"], "1.234");
    assert_eq!(compute["line_total"], "2.468");
}

#[test]
fn repeated_tenths_total_exactly() {
    // Every line (switch x1, compute x2, fiber cable x1, copper cable x1) is
    // priced 0.10 USD.
    let rows = costed_rows("0.1", "USD").unwrap();
    assert_eq!(compute_row(&rows)["unit_price"], "0.10");
    assert_eq!(grand_total(&rows)["line_total"], "0.50");
}

#[test]
fn excess_authored_precision_fails_closed() {
    let error = costed_rows("0.005", "USD").unwrap_err();
    assert!(
        format!("{error:#}").contains("precision"),
        "excess precision must not be rounded silently: {error:#}"
    );
}

#[test]
fn unknown_currency_fails_closed() {
    let error = costed_rows("1.00", "ZZZ").unwrap_err();
    assert!(format!("{error:#}").contains("ZZZ"), "{error:#}");
}

#[test]
fn line_total_overflow_fails_closed() {
    let error = costed_rows("100000000000000000000000000000000000", "USD").unwrap_err();
    assert!(format!("{error:#}").contains("overflow"), "{error:#}");
}

fn costed_maps(
    resolve: impl Fn(&BomLine) -> anyhow::Result<ResolvedCost>,
) -> (
    fabric_artifacts::CostedBomSummary,
    Vec<std::collections::BTreeMap<String, String>>,
) {
    let view = trusted(mixed_media_fabric());
    let dir = tempfile::tempdir().unwrap();
    let summary = generate_validated_costed_bom(&view, resolve, dir.path()).unwrap();
    let rows = support::csv_maps(&summary.path);
    (summary, rows)
}

fn with_status<'a>(
    rows: &'a [std::collections::BTreeMap<String, String>],
    status: &str,
) -> Vec<&'a std::collections::BTreeMap<String, String>> {
    rows.iter()
        .filter(|row| row["price_status"] == status)
        .collect()
}

/// RT-ARCH-757: a partial total is a priced subtotal plus an explicit count
/// of unpriced lines, never a grand total.
#[test]
fn costed_bom_with_an_unpriced_row_marks_the_total_incomplete() {
    let (summary, rows) = costed_maps(|line: &BomLine| {
        let leaf = line
            .part
            .as_ref()
            .is_some_and(|part| part.part_number == "LEAF-SWITCH");
        Ok(ResolvedCost {
            part_key: leaf.then(|| "leaf".to_owned()),
            part_number: leaf.then(|| "LEAF-SWITCH".to_owned()),
            unit_price: leaf.then(|| support::price("1000.00", "USD")).transpose()?,
            currency: if leaf { "USD".into() } else { String::new() },
        })
    });
    assert!(with_status(&rows, "grand_total").is_empty(), "{rows:?}");
    let subtotal = with_status(&rows, "priced_subtotal");
    assert_eq!(subtotal.len(), 1, "{rows:?}");
    assert_eq!(subtotal[0]["currency"], "USD");
    assert_eq!(subtotal[0]["line_total"], "1000.00");
    let unpriced_marker = with_status(&rows, "unpriced_lines");
    assert_eq!(unpriced_marker.len(), 1, "{rows:?}");
    assert_eq!(unpriced_marker[0]["quantity"], "3");
    let unpriced = with_status(&rows, "unpriced");
    assert_eq!(unpriced.len(), 3, "{rows:?}");
    for row in unpriced {
        assert_eq!(row["unit_price"], "", "{row:?}");
        assert_eq!(row["line_total"], "", "{row:?}");
        assert_eq!(row["currency"], "", "{row:?}");
    }
    assert_eq!(summary.unpriced_count, 3);
    assert_eq!(summary.line_count, 4);
}

/// RT-ARCH-757: a fully priced BOM has one grand total per currency.
#[test]
fn fully_priced_costed_bom_writes_one_grand_total_per_currency_and_no_unpriced_marker() {
    let (summary, rows) = costed_maps(resolver("1.00", "USD"));
    let totals = with_status(&rows, "grand_total");
    assert_eq!(totals.len(), 1, "{rows:?}");
    assert_eq!(totals[0]["currency"], "USD");
    assert_eq!(totals[0]["line_total"], "5.00");
    assert!(with_status(&rows, "priced_subtotal").is_empty(), "{rows:?}");
    assert!(with_status(&rows, "unpriced_lines").is_empty(), "{rows:?}");
    assert_eq!(summary.unpriced_count, 0);
}
