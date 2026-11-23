use chrono::NaiveDate;
use pinto::model::Decimal;
use pinto::{
    loader,
    reports::{self, Basis, Interval, Query},
};
use std::str::FromStr;
fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
fn n(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}
const OPEN: &str = r#"
option "operating_currency" "USD"
2024-01-01 open Assets:Bank:Cash
2024-01-01 open Assets:Investments
2024-01-01 open Assets:Foreign
2024-01-01 open Liabilities:Card
2024-01-01 open Income:Work
2024-01-01 open Expenses:Living
2024-01-01 open Equity:Start
"#;
const ENTRIES: &str = r#"
2024-01-02 * "Opening funds"
  Assets:Bank:Cash 1000 USD
  Equity:Start
2024-01-03 * "Income"
  Assets:Bank:Cash 200 USD
  Income:Work
2024-01-04 * "Spending on credit"
  Expenses:Living 60 USD
  Liabilities:Card
2024-01-05 * "Acquire invented investment"
  Assets:Investments 10 ORB {10 USD}
  Assets:Bank:Cash -100 USD
2024-01-31 price ORB 12 USD
2024-02-01 * "Pay credit card"
  Liabilities:Card 60 USD
  Assets:Bank:Cash -60 USD
2024-03-01 * "Refund"
  Assets:Bank:Cash 10 USD
  Expenses:Living -10 USD
2024-03-31 price ORB 15 USD
2024-04-01 * "New quarter"
  Assets:Bank:Cash 500 USD
  Income:Work
2024-05-01 price ORB 999 USD
"#;
fn report(body: &str, query: Query) -> reports::Report {
    let snapshot = loader::from_text(&format!("{OPEN}{body}"));
    assert!(snapshot.valid, "{:?}", snapshot.diagnostics);
    reports::build(&snapshot, query).unwrap()
}
fn query() -> Query {
    Query {
        as_of: Some(date("2024-03-31")),
        from: Some(date("2024-01-01")),
        ..Query::default()
    }
}
#[test]
fn balance_sheet_and_history_respect_prices_dates_and_liability_signs() {
    let r = report(ENTRIES, query());
    assert_eq!(r.periods.len(), 3);
    assert_eq!(r.periods[0].assets.amount, Some(n("1220")));
    assert_eq!(r.periods[0].liabilities.amount, Some(n("60")));
    assert_eq!(r.periods[0].net_worth.amount, Some(n("1160")));
    assert_eq!(r.periods[1].net_worth.amount, Some(n("1160")));
    assert_eq!(r.balance_sheet.net_worth.amount, Some(n("1200")));
    assert_eq!(
        r.balance_sheet
            .assets
            .rows
            .iter()
            .find(|r| r.account == "Assets:Bank")
            .unwrap()
            .value
            .amount,
        Some(n("1050"))
    );
    // Parent rollups must not be added twice to the section total.
    assert_eq!(r.balance_sheet.assets.total.amount, Some(n("1200")));
    assert_eq!(r.periods[2].net_income.amount, Some(n("10")));
}
#[test]
fn monthly_and_quarterly_income_exclude_transfers_and_revaluation() {
    let m = report(ENTRIES, query());
    assert_eq!(m.periods[0].income.total.amount, Some(n("200")));
    assert_eq!(m.periods[0].expenses.total.amount, Some(n("60")));
    assert_eq!(m.periods[0].net_income.amount, Some(n("140")));
    assert_eq!(m.periods[1].net_income.amount, Some(n("0")));
    let q = report(
        ENTRIES,
        Query {
            interval: Interval::Quarter,
            as_of: Some(date("2024-04-15")),
            ..query()
        },
    );
    assert_eq!(q.periods.len(), 2);
    assert_eq!(q.periods[0].net_income.amount, Some(n("150")));
    assert!(!q.periods[0].partial);
    assert_eq!(q.periods[1].net_income.amount, Some(n("500")));
    assert!(q.periods[1].partial);
    assert_eq!(m.periods[1].end, date("2024-02-29"));
}
#[test]
fn range_start_clips_flows_but_preserves_opening_balances() {
    let r = report(
        ENTRIES,
        Query {
            from: Some(date("2024-01-04")),
            ..query()
        },
    );
    assert_eq!(r.periods[0].net_income.amount, Some(n("-60")));
    assert_eq!(r.periods[0].net_worth.amount, Some(n("1160")));
    assert!(r.periods[0].partial);
}
#[test]
fn market_fallback_cost_basis_and_missing_prices_are_explicit() {
    let body = "2024-01-02 *\n  Assets:Investments 2 ORB {10 USD}\n  Assets:Bank:Cash -20 USD\n";
    let r = report(body, query());
    assert!(r.balance_sheet.net_worth.cost_fallback.contains("ORB"));
    assert_eq!(r.balance_sheet.net_worth.amount, Some(n("0")));
    let cost = report(
        ENTRIES,
        Query {
            basis: Basis::Cost,
            ..query()
        },
    );
    assert_eq!(cost.balance_sheet.net_worth.amount, Some(n("1150")));
    assert!(cost.balance_sheet.net_worth.cost_fallback.is_empty());
    let missing = report(
        "2024-01-02 *\n  Assets:Foreign 5 EUR\n  Equity:Start\n",
        query(),
    );
    assert_eq!(missing.balance_sheet.net_worth.amount, None);
    assert_eq!(missing.balance_sheet.net_worth.unpriced["EUR"], n("5"));
}
#[test]
fn currency_paths_use_only_available_rates_and_income_uses_posting_day() {
    let body = r#"
2024-01-01 price EUR 2 GBP
2024-01-01 price GBP 3 USD
2024-01-02 *
  Assets:Foreign 5 EUR
  Income:Work -5 EUR
2024-02-01 price EUR 4 GBP
"#;
    let r = report(body, query());
    assert_eq!(r.periods[0].income.total.amount, Some(n("30")));
    assert_eq!(r.periods[1].net_worth.amount, Some(n("60")));
    let inverse = report(
        body,
        Query {
            currency: Some("EUR".into()),
            ..query()
        },
    );
    assert_eq!(inverse.balance_sheet.net_worth.amount, Some(n("5")));
    let before_price = report(
        "2024-01-02 *\n  Assets:Foreign 5 EUR\n  Income:Work -5 EUR\n2024-02-01 price EUR 2 USD\n",
        query(),
    );
    assert!(before_price.periods[0].income.total.amount.is_none());
    assert!(before_price.periods[0].net_worth.amount.is_none());
    assert_eq!(before_price.periods[1].net_worth.amount, Some(n("10")));
}
#[test]
fn renamed_roots_and_parent_postings_are_aggregated_once() {
    let snapshot = loader::from_text(
        "option \"name_assets\" \"Resources\"\noption \"name_income\" \"Revenue\"\n2024-01-01 open Resources:Bank\n2024-01-01 open Resources:Bank:Cash\n2024-01-01 open Revenue:Work\n2024-01-02 *\n  Resources:Bank 10 USD\n  Resources:Bank:Cash 20 USD\n  Revenue:Work -30 USD\n",
    );
    assert!(snapshot.valid);
    let r = reports::build(&snapshot, query()).unwrap();
    assert_eq!(r.balance_sheet.assets.total.amount, Some(n("30")));
    assert_eq!(r.balance_sheet.assets.rows[0].value.amount, Some(n("30")));
    assert_eq!(r.periods[0].income.total.amount, Some(n("30")));
}
#[test]
fn invalid_ledgers_and_invalid_or_excessive_ranges_are_rejected() {
    let invalid = loader::from_text("2024-01-01 *\n  Assets:Missing 5 USD\n");
    assert!(reports::build(&invalid, query()).is_err());
    let empty = loader::from_text("");
    for q in [
        Query {
            from: Some(date("2025-01-01")),
            ..query()
        },
        Query {
            from: Some(date("1900-01-01")),
            ..query()
        },
        Query {
            currency: Some("UNKNOWN".into()),
            ..query()
        },
    ] {
        assert!(reports::build(&empty, q).is_err());
    }
    let report = reports::build(&empty, query()).unwrap();
    assert_eq!(report.balance_sheet.net_worth.amount, Some(n("0")));
    assert_eq!(report.periods.len(), 3);
}

#[test]
fn zero_price_replaces_old_quote_and_has_no_infinite_inverse() {
    let body = "2024-01-02 *\n  Assets:Investments 2 ORB {10 USD}\n  Assets:Bank:Cash -20 USD\n2024-01-31 price ORB 12 USD\n2024-02-01 price ORB 0 USD\n";
    let r = report(body, query());
    assert_eq!(r.periods[0].net_worth.amount, Some(n("4")));
    assert_eq!(r.periods[1].net_worth.amount, Some(n("-20")));
    assert!(r.periods[1].net_worth.cost_fallback.is_empty());
    let inverse = report(
        body,
        Query {
            currency: Some("ORB".into()),
            ..query()
        },
    );
    assert!(inverse.periods[1].net_worth.amount.is_none());
}

#[test]
fn period_income_honors_posting_cost_and_price_weights() {
    let body = "2024-01-02 *\n  Assets:Foreign 5 EUR @ 2 USD\n  Income:Work -5 EUR @ 2 USD\n2024-01-03 *\n  Expenses:Living 2 ORB {3 USD}\n  Assets:Bank:Cash -6 USD\n";
    let r = report(body, query());
    assert_eq!(r.periods[0].income.total.amount, Some(n("10")));
    assert_eq!(r.periods[0].expenses.total.amount, Some(n("6")));
    assert_eq!(r.periods[0].net_income.amount, Some(n("4")));
}

#[test]
fn balance_only_preserves_the_full_reports_as_of_valuation() {
    for basis in [reports::Basis::Market, reports::Basis::Cost] {
        let q = Query { basis, ..query() };
        let full = serde_json::to_value(report(ENTRIES, q.clone())).unwrap();
        let sheet = serde_json::to_value(report(
            ENTRIES,
            Query {
                balance_only: true,
                ..q
            },
        ))
        .unwrap();
        let mut expected = full;
        expected["periods"] = serde_json::json!([]);
        assert_eq!(sheet, expected);
    }
}
