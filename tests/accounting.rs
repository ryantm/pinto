use pinto::{loader::from_text, model::*};
use std::str::FromStr;
const OPEN: &str = "2024-01-01 open Assets:Cash\n2024-01-01 open Assets:Stock\n2024-01-01 open Equity:Start\n2024-01-01 open Income:Gain\n2024-01-01 open Expenses:Food\n";
fn valid(body: &str) -> Snapshot {
    let s = from_text(&format!("{OPEN}{body}"));
    assert!(s.valid, "{:?}", s.diagnostics);
    s
}
fn n(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}
#[test]
fn interpolation_and_date_start_balance() {
    let s = valid(
        "2024-01-02 * \"seed\"\n  Assets:Cash 90.00 USD\n  Equity:Start\n2024-01-03 * \"food\"\n  Expenses:Food 12.25 USD\n  Assets:Cash\n2024-01-03 balance Assets:Cash 90.00 USD\n2024-01-04 balance Assets:Cash 77.75 USD\n",
    );
    assert_eq!(s.balances["Assets:Cash"]["USD"], n("77.75"));
}
#[test]
fn per_total_prices_have_signed_weights() {
    let s = valid(
        "2024-01-02 * \"exchange\"\n  Assets:Cash -5 EUR @@ 7 USD\n  Equity:Start\n2024-01-03 * \"exchange\"\n  Assets:Cash 2 EUR @ 1.5 USD\n  Equity:Start\n",
    );
    assert_eq!(s.balances["Equity:Start"]["USD"], n("4"));
}
#[test]
fn compound_total_cost_and_gain() {
    let s = valid(
        "2024-01-02 * \"buy\"\n  Assets:Stock 4 ORB {5 # 2 USD}\n  Assets:Cash\n2024-01-03 * \"sell\"\n  Assets:Stock -2 ORB {} @ 8 USD\n  Assets:Cash 16 USD\n  Income:Gain\n",
    );
    assert_eq!(s.balances["Income:Gain"]["USD"], n("-5"));
    let s = valid("2024-01-02 * \"buy\"\n  Assets:Stock 4 ORB {{22 USD}}\n  Assets:Cash\n");
    assert_eq!(
        s.positions
            .iter()
            .find_map(|p| p.cost.as_ref())
            .unwrap()
            .number,
        n("5.5")
    );
}
#[test]
fn all_booking_methods_and_strict_ambiguity() {
    for (method, expected) in [
        ("FIFO", "-20"),
        ("LIFO", "-8"),
        ("HIFO", "-8"),
        ("AVERAGE", "-14"),
        ("STRICT_WITH_SIZE", "-8"),
    ] {
        let open = OPEN
            .replace("open Assets:Stock", "open Assets:Stock \"METHOD\"")
            .replace("METHOD", method);
        let s = from_text(&format!(
            "{open}2024-01-02 * \"first\"\n  Assets:Stock 3 ORB {{2 USD}}\n  Assets:Cash\n2024-01-03 * \"second\"\n  Assets:Stock 2 ORB {{8 USD}}\n  Assets:Cash\n2024-01-04 * \"sale\"\n  Assets:Stock -2 ORB {{}}\n  Assets:Cash 24 USD\n  Income:Gain\n"
        ));
        assert!(s.valid, "{method} {:?}", s.diagnostics);
        // Weighted average of 3*2 + 2*8 is 4.4 per unit.
        assert_eq!(
            s.balances["Income:Gain"]["USD"],
            n(if method == "AVERAGE" {
                "-15.2"
            } else {
                expected
            }),
            "{method}"
        );
    }
    let s = from_text(&format!(
        "{OPEN}2024-01-02 *\n  Assets:Stock 2 ORB {{2 USD}}\n  Assets:Cash\n2024-01-03 *\n  Assets:Stock 3 ORB {{3 USD}}\n  Assets:Cash\n2024-01-04 *\n  Assets:Stock -1 ORB {{}}\n  Assets:Cash\n"
    ));
    assert!(s.diagnostics.iter().any(|d| d.code == "booking.ambiguous"));
    assert_eq!(s.balances["Assets:Stock"]["ORB"], n("5"));
}
#[test]
fn padding_is_inserted_on_pad_date_and_parent_checks_work() {
    let s = valid(
        "2024-01-01 pad Assets:Cash Equity:Start\n2024-01-02 *\n  Assets:Cash -8 USD\n  Expenses:Food\n2024-01-03 balance Assets:Cash 42 USD\n2024-01-04 balance Assets:Cash 42 USD\n",
    );
    assert_eq!(s.balances["Equity:Start"]["USD"], n("-50"));
    let generated = s.entries.iter().find(|e| e.generated).unwrap();
    assert_eq!(generated.date.to_string(), "2024-01-01");
}
#[test]
fn unknown_groups_and_large_literals_with_decimal_context() {
    let s = valid(
        "2024-01-02 *\n  Assets:Cash 100000000000000000000000000000000000.12 USD\n  Equity:Start\n2024-01-03 *\n  Assets:Cash 2 USD\n  Assets:Cash 3 EUR\n  Equity:Start\n",
    );
    assert_eq!(s.balances["Equity:Start"]["EUR"], n("-3"));
    assert_eq!(
        s.balances["Equity:Start"]["USD"],
        n("-100000000000000000000000000000000000")
    );
    let Directive::Transaction { postings, .. } = &s.entries[5].directive else {
        panic!()
    };
    assert_eq!(
        postings[0].units.number,
        Some(n("100000000000000000000000000000000000.12"))
    );
}
#[test]
fn rejects_account_errors_and_unknown_extensions() {
    let s = from_text(
        "plugin \"arbitrary.python\"\noption \"unknown\" \"value\"\n2024-01-01 *\n  Assets:Missing 5 USD\n  Equity:Missing\n",
    );
    assert!(!s.valid);
    for code in ["extension.plugin", "option.unsupported", "account.unopened"] {
        assert!(s.diagnostics.iter().any(|d| d.code == code));
    }
}
#[test]
fn precision_tolerance_and_atomic_rejection() {
    valid("2024-01-02 *\n  Assets:Cash 1.00 USD\n  Equity:Start -1.004 USD\n");
    let s = from_text(&format!(
        "{OPEN}2024-01-02 *\n  Assets:Cash 1 USD\n  Equity:Start -2 USD\n"
    ));
    assert!(!s.valid);
    assert!(s.balances.is_empty());
}

#[test]
fn failed_reduction_preserves_lots_and_unrelated_accounts() {
    let s = from_text(&format!(
        "{OPEN}\
         2024-01-02 *\n  Assets:Stock 4 ORB {{5 USD}}\n  Assets:Cash\n\
         2024-01-03 *\n  Expenses:Food 3 USD\n  Equity:Start\n\
         2024-01-04 *\n  Assets:Stock -2 ORB {{5 USD}}\n  Assets:Cash 9 USD\n\
         2024-01-05 *\n  Assets:Stock -4 ORB {{5 USD}}\n  Assets:Cash 20 USD\n"
    ));
    assert_eq!(s.error_count(), 1, "{:?}", s.diagnostics);
    assert_eq!(s.diagnostics[0].code, "transaction.unbalanced");
    assert!(s.positions.iter().all(|p| p.account != "Assets:Stock"));
    assert!(s.positions.iter().all(|p| p.account != "Assets:Cash"));
    assert_eq!(s.balances["Expenses:Food"]["USD"], n("3"));
    assert_eq!(s.balances["Equity:Start"]["USD"], n("-3"));
}

#[test]
fn rounding_accumulates_with_existing_positions_and_duplicate_accounts() {
    let s = from_text(&format!(
        "{}{}",
        OPEN.replace("Equity:Start", "Capital:Start"),
        "option \"name_equity\" \"Capital\"\n\
         option \"account_rounding\" \"Rounding\"\n\
         2024-01-01 open Capital:Rounding\n\
         2024-01-02 *\n  Assets:Cash 1.00 USD\n  Assets:Cash 2.00 USD\n  Capital:Rounding -3.004 USD\n\
         2024-01-03 *\n  Assets:Cash 1.00 USD\n  Assets:Cash 2.00 USD\n  Expenses:Food -3.004 USD\n"
    ));
    assert!(s.valid, "{:?}", s.diagnostics);
    assert_eq!(s.balances["Assets:Cash"]["USD"], n("6"));
    assert_eq!(s.balances["Capital:Rounding"]["USD"], n("-2.996"));
    assert_eq!(s.balances["Expenses:Food"]["USD"], n("-3.004"));
}
#[test]
fn infer_cost_and_unit_amount() {
    let s = valid(
        "2024-01-02 *\n  Assets:Stock 4 ORB {USD}\n  Assets:Cash -20 USD\n2024-01-03 *\n  Assets:Stock ORB {5 USD}\n  Assets:Cash -10 USD\n",
    );
    assert_eq!(s.balances["Assets:Stock"]["ORB"], n("6"));
}

#[test]
fn total_cost_selects_the_matching_lot() {
    let s = valid(
        "2024-01-02 *\n  Assets:Stock 3 ORB {2 USD}\n  Assets:Cash\n2024-01-03 *\n  Assets:Stock 4 ORB {7 USD}\n  Assets:Cash\n2024-01-04 *\n  Assets:Stock -2 ORB {{14 USD}}\n  Assets:Cash 18 USD\n  Income:Gain\n",
    );
    assert_eq!(s.balances["Income:Gain"]["USD"], n("-4"));
}
#[test]
fn zero_residual_does_not_create_extra_currency_postings() {
    let s = valid("2024-01-02 *\n  Assets:Cash -3 USD\n  Expenses:Food 3 USD\n  Equity:Start\n");
    let Directive::Transaction { postings, .. } = &s.entries.last().unwrap().directive else {
        panic!()
    };
    assert_eq!(postings.len(), 2);
}
#[test]
fn transactions_on_close_date_are_allowed() {
    valid("2024-01-02 close Assets:Cash\n2024-01-02 *\n  Assets:Cash 5 USD\n  Equity:Start\n");
}

#[test]
fn assertions_allow_one_last_digit_and_explicit_tolerance_overrides() {
    valid(
        "2024-01-02 *\n  Assets:Cash 1.009 USD\n  Equity:Start\n2024-01-03 balance Assets:Cash 1.00 USD\n",
    );
    let s = from_text(&format!(
        "{OPEN}2024-01-02 *\n  Assets:Cash 1.009 USD\n  Equity:Start\n2024-01-03 balance Assets:Cash 1.00 ~ 0.005 USD\n"
    ));
    assert!(s.diagnostics.iter().any(|d| d.code == "balance.mismatch"));
}
#[test]
fn recurring_total_cost_rounds_weight_in_decimal_context() {
    let s = valid("2024-01-02 *\n  Assets:Stock 7 ORB {{20 USD}}\n  Assets:Cash\n");
    assert_eq!(s.balances["Assets:Cash"]["USD"], n("-20"));
}

#[test]
fn inferred_fifo_reduction_can_split_lots() {
    let open = OPEN.replace("open Assets:Stock", "open Assets:Stock \"FIFO\"");
    let s = from_text(&format!(
        "{open}2024-01-02 *\n  Assets:Stock 2 ORB {{3 USD}}\n  Assets:Cash\n2024-01-03 *\n  Assets:Stock 4 ORB {{3 USD}}\n  Assets:Cash\n2024-01-04 *\n  Assets:Stock ORB {{3 USD}}\n  Assets:Cash 12 USD\n"
    ));
    assert!(s.valid, "{:?}", s.diagnostics);
    assert_eq!(s.balances["Assets:Stock"]["ORB"], n("2"));
}

#[test]
fn total_price_is_normalized_before_interpolation() {
    let s = valid("2024-01-02 *\n  Assets:Cash -3 EUR @@ 2 USD\n  Equity:Start\n");
    let Directive::Transaction { postings, .. } = &s.entries.last().unwrap().directive else {
        panic!()
    };
    assert!(!postings[0].price.as_ref().unwrap().total);
    assert_eq!(
        postings[0].price.as_ref().unwrap().amount.number,
        Some(n("0.6666666666666666666666666667"))
    );
    assert_eq!(s.balances["Equity:Start"]["USD"], n("2"));
    let s = from_text(&format!(
        "{OPEN}2024-01-02 *\n  Assets:Cash 0 EUR @@ 5 USD\n  Equity:Start\n"
    ));
    assert!(s.diagnostics.iter().any(|d| d.code == "price.zero_units"));
}

#[test]
fn unused_pad_and_default_balance_tolerance_are_reported() {
    let s = from_text(&format!(
        "{OPEN}2024-01-01 pad Assets:Cash Equity:Start\n2024-01-02 balance Assets:Cash 0 USD\n"
    ));
    assert!(s.diagnostics.iter().any(|d| d.code == "pad.unused"));
    let s = from_text(&format!(
        "option \"inferred_tolerance_default\" \"USD:0.01\"\n{OPEN}2024-01-02 *\n  Assets:Cash 1.015 USD\n  Equity:Start\n2024-01-03 balance Assets:Cash 1 USD\n"
    ));
    assert!(s.diagnostics.iter().any(|d| d.code == "balance.mismatch"));
}

#[test]
fn parent_assertion_skips_lexically_adjacent_siblings() {
    valid(
        r#"2024-01-01 open Assets:Cash-Box
2024-01-01 open Assets:Cash:Drawer
2024-01-02 * "Split funds"
  Assets:Cash 3 USD
  Assets:Cash-Box 4 USD
  Assets:Cash:Drawer 2 USD
  Equity:Start
2024-01-03 balance Assets:Cash 5 USD
"#,
    );
}

#[test]
fn failed_uncosted_transaction_preserves_unmutated_postings_and_balances() {
    let s = from_text(&format!(
        "{OPEN}\
         2024-01-02 *\n  Assets:Cash 10 USD\n  Equity:Start\n\
         2024-01-03 *\n  Assets:Cash 5 USD\n  Expenses:Food -4 USD\n\
         2024-01-04 *\n  Assets:Cash 2 EUR @ -1.5 USD\n  Equity:Start\n"
    ));
    assert!(!s.valid);
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d.code == "transaction.unbalanced")
    );
    assert!(s.diagnostics.iter().any(|d| d.code == "price.negative"));
    assert_eq!(s.balances["Assets:Cash"]["USD"], n("10"));
    assert_eq!(s.balances["Equity:Start"]["USD"], n("-10"));
    let Directive::Transaction { postings, .. } = &s.entries[7].directive else {
        panic!()
    };
    assert!(postings[1].units.number.is_none());
    assert!(!postings[1].inferred);
}
