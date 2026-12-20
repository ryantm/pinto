use chrono::NaiveDate;
use pinto::{
    loader::from_text,
    model::*,
    reports::{self, Basis, Interval, Query},
};
use std::str::FromStr;

const OPEN: &str = "\
2025-01-01 open Assets:Cash\n\
2025-01-01 open Assets:Stock\n\
2025-01-01 open Assets:Eur\n\
2025-01-01 open Assets:Brokerage\n\
2025-01-01 open Assets:A\n\
2025-01-01 open Assets:B\n\
2025-01-01 open Equity:Start\n\
2025-01-01 open Income:Gain\n\
2025-01-01 open Expenses:Food\n";

fn n(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

/// D-1: Repeating decimal total cost `{{10 USD}}` and total price `@@ 10 USD`
/// must balance cleanly against `-10 USD` and infer exact `-10 USD` without 1-ULP loss.
#[test]
fn d1_total_cost_and_total_price_exact_weight() {
    let s1 = from_text(&format!(
        "{OPEN}2025-01-02 * \"Buy 3 for 10 total\"\n  Assets:Stock 3 ORB {{{{10 USD}}}}\n  Assets:Cash -10 USD\n"
    ));
    assert!(
        s1.valid,
        "3 ORB {{{{10 USD}}}} / -10 USD failed: {:?}",
        s1.diagnostics
    );
    assert_eq!(s1.balances["Assets:Cash"]["USD"], n("-10"));

    let s2 = from_text(&format!(
        "{OPEN}2025-01-02 * \"Convert 3 EUR for 10 USD total\"\n  Assets:Eur 3 EUR @@ 10 USD\n  Assets:Cash -10 USD\n"
    ));
    assert!(
        s2.valid,
        "3 EUR @@ 10 USD / -10 USD failed: {:?}",
        s2.diagnostics
    );
    assert_eq!(s2.balances["Assets:Cash"]["USD"], n("-10"));

    let s3 = from_text(&format!(
        "{OPEN}2025-01-02 * \"Infer cash from total cost\"\n  Assets:Stock 3 ORB {{{{10 USD}}}}\n  Assets:Cash\n"
    ));
    assert!(s3.valid, "{:?}", s3.diagnostics);
    assert_eq!(s3.balances["Assets:Cash"]["USD"], n("-10"));

    let s4 = from_text(&format!(
        "{OPEN}2025-01-02 * \"Infer per-unit cost 10/3\"\n  Assets:Stock 3 ORB {{USD}}\n  Assets:Cash -10 USD\n"
    ));
    assert!(
        s4.valid,
        "3 ORB {{USD}} / -10 USD failed: {:?}",
        s4.diagnostics
    );
}

/// D-2: Same-currency price (`5 USD @ 2 USD`) and same-currency cost (`5 USD {2 USD}`)
/// must be rejected so single-currency double-entry conservation cannot be violated.
#[test]
fn d2_rejects_same_currency_price_and_cost() {
    let s1 = from_text(&format!(
        "{OPEN}2025-01-02 * \"Same currency price\"\n  Assets:A 5 USD @ 2 USD\n  Assets:B -10 USD\n"
    ));
    assert!(!s1.valid, "Expected same-currency price to be rejected");
    assert!(
        s1.diagnostics
            .iter()
            .any(|d| d.code == "price.same_currency"),
        "Expected price.same_currency, got {:?}",
        s1.diagnostics
    );
    assert!(s1.balances.is_empty());

    let s2 = from_text(&format!(
        "{OPEN}2025-01-02 * \"Same currency cost\"\n  Assets:A 5 USD {{2 USD}}\n  Assets:B -10 USD\n"
    ));
    assert!(!s2.valid, "Expected same-currency cost to be rejected");
    assert!(
        s2.diagnostics
            .iter()
            .any(|d| d.code == "cost.same_currency"),
        "Expected cost.same_currency, got {:?}",
        s2.diagnostics
    );
    assert!(s2.balances.is_empty());

    let s3 = from_text(&format!(
        "{OPEN}2025-01-02 * \"Same currency total price\"\n  Assets:A 5 USD @@ 10 USD\n  Assets:B -10 USD\n"
    ));
    assert!(!s3.valid);
    assert!(
        s3.diagnostics
            .iter()
            .any(|d| d.code == "price.same_currency")
    );
}

/// D-3: AVERAGE booking and `{*}` merge must not leave phantom lots in reports::build.
/// Full report and balance_only report must agree identically, with zero cost_fallback
/// and zero residual after full liquidation.
#[test]
fn d3_average_booking_report_no_phantom_lots() {
    let open = OPEN.replace("open Assets:Stock", "open Assets:Stock \"AVERAGE\"");
    let s = from_text(&format!(
        "{open}\
         2025-01-02 * \"Buy 1\"\n  Assets:Stock 2 ORB {{10 USD}}\n  Assets:Cash -20 USD\n\
         2025-01-03 * \"Buy 2\"\n  Assets:Stock 2 ORB {{20 USD}}\n  Assets:Cash -40 USD\n\
         2025-01-04 * \"Sell all\"\n  Assets:Stock -4 ORB {{}} @ 25 USD\n  Assets:Cash 100 USD\n  Income:Gain\n"
    ));
    assert!(s.valid, "{:?}", s.diagnostics);
    assert!(
        s.positions.iter().all(|p| p.account != "Assets:Stock"),
        "Engine should have 0 stock lots after full sale"
    );

    let full_market = reports::build(
        &s,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Market,
            balance_only: false,
        },
    )
    .unwrap();
    let bal_market = reports::build(
        &s,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Market,
            balance_only: true,
        },
    )
    .unwrap();

    assert_eq!(
        full_market.balance_sheet.assets.total.amount,
        bal_market.balance_sheet.assets.total.amount
    );
    assert_eq!(
        full_market.balance_sheet.assets.total.cost_fallback,
        bal_market.balance_sheet.assets.total.cost_fallback,
        "Full report must not emit phantom cost_fallback after full AVERAGE liquidation"
    );
    assert!(
        full_market
            .balance_sheet
            .assets
            .total
            .cost_fallback
            .is_empty(),
        "Expected empty cost_fallback, got {:?}",
        full_market.balance_sheet.assets.total.cost_fallback
    );
    assert!(
        full_market
            .balance_sheet
            .assets
            .rows
            .iter()
            .all(|r| r.account != "Assets:Stock"),
        "Fully sold Assets:Stock should not appear as a phantom row"
    );

    // Also test partial AVERAGE sale on Cost basis: 3@2 + 2@8 = 5@4.4, sell 2 -> remaining 3@4.4 = 13.2 USD
    let s_partial = from_text(&format!(
        "{open}\
         2025-01-02 * \"Buy 1\"\n  Assets:Stock 3 ORB {{2 USD}}\n  Assets:Cash -6 USD\n\
         2025-01-03 * \"Buy 2\"\n  Assets:Stock 2 ORB {{8 USD}}\n  Assets:Cash -16 USD\n\
         2025-01-04 * \"Sell partial\"\n  Assets:Stock -2 ORB {{}} @ 12 USD\n  Assets:Cash 24 USD\n  Income:Gain\n"
    ));
    assert!(s_partial.valid, "{:?}", s_partial.diagnostics);
    let full_cost = reports::build(
        &s_partial,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Cost,
            balance_only: false,
        },
    )
    .unwrap();
    let bal_cost = reports::build(
        &s_partial,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Cost,
            balance_only: true,
        },
    )
    .unwrap();
    assert_eq!(
        full_cost.balance_sheet.assets.total.amount,
        bal_cost.balance_sheet.assets.total.amount
    );
    let stock_row = full_cost
        .balance_sheet
        .assets
        .rows
        .iter()
        .find(|r| r.account == "Assets:Stock")
        .expect("Assets:Stock row");
    assert_eq!(stock_row.value.amount, Some(n("13.2")));

    // Case A: Single brokerage account holding cash + fully liquidated AVERAGE stock
    // must NOT emit phantom cost_fallback for ORB!
    let open_brok = OPEN.replace("open Assets:Brokerage", "open Assets:Brokerage \"AVERAGE\"");
    let s_brok = from_text(&format!(
        "{open_brok}\
         2025-01-01 * \"Fund\"\n  Assets:Brokerage 100 USD\n  Equity:Start\n\
         2025-01-02 * \"Buy 1\"\n  Assets:Brokerage 2 ORB {{10 USD}}\n  Assets:Brokerage -20 USD\n\
         2025-01-03 * \"Buy 2\"\n  Assets:Brokerage 2 ORB {{20 USD}}\n  Assets:Brokerage -40 USD\n\
         2025-01-04 * \"Sell all\"\n  Assets:Brokerage -4 ORB {{}} @ 25 USD\n  Assets:Brokerage 100 USD\n  Income:Gain\n"
    ));
    assert!(s_brok.valid, "{:?}", s_brok.diagnostics);
    let full_brok = reports::build(
        &s_brok,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Market,
            balance_only: false,
        },
    )
    .unwrap();
    let bal_brok = reports::build(
        &s_brok,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Market,
            balance_only: true,
        },
    )
    .unwrap();
    assert_eq!(
        full_brok.balance_sheet.assets.total.cost_fallback,
        bal_brok.balance_sheet.assets.total.cost_fallback,
        "Full report leaked phantom cost_fallback {:?} on fully sold AVERAGE position in brokerage account",
        full_brok.balance_sheet.assets.total.cost_fallback
    );

    // Case B: Non-terminating AVERAGE cost (50/3) fully liquidated must leave 0 residual
    // and match balance_only identically!
    let s_rep = from_text(&format!(
        "{open}\
         2025-01-02 * \"Buy 1\"\n  Assets:Stock 1 ORB {{10 USD}}\n  Assets:Cash -10 USD\n\
         2025-01-03 * \"Buy 2\"\n  Assets:Stock 2 ORB {{20 USD}}\n  Assets:Cash -40 USD\n\
         2025-01-04 * \"Sell all\"\n  Assets:Stock -3 ORB {{}} @ 25 USD\n  Assets:Cash 75 USD\n  Income:Gain\n"
    ));
    assert!(s_rep.valid, "{:?}", s_rep.diagnostics);
    let full_rep = reports::build(
        &s_rep,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Cost,
            balance_only: false,
        },
    )
    .unwrap();
    let bal_rep = reports::build(
        &s_rep,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Cost,
            balance_only: true,
        },
    )
    .unwrap();
    assert_eq!(
        full_rep.balance_sheet.assets.total.amount, bal_rep.balance_sheet.assets.total.amount,
        "Full report disagreed with balance_only after full AVERAGE liquidation"
    );
    assert!(
        full_rep
            .balance_sheet
            .assets
            .rows
            .iter()
            .all(|r| r.account != "Assets:Stock"),
        "Full report left phantom Assets:Stock row after full AVERAGE liquidation: {:?}",
        full_rep.balance_sheet.assets.rows
    );
}

/// D-4: Zero-unit costed postings (`0 ORB {5 USD}` and `0 ORB {5 USD, 2025-01-02}`)
/// must both be consistently rejected with `cost.zero_units`.
#[test]
fn d4_zero_unit_costed_posting_rejected_consistently() {
    for body in [
        "2025-01-02 *\n  Assets:Stock 0 ORB {5 USD}\n  Assets:Cash 0 USD\n",
        "2025-01-02 *\n  Assets:Stock 0 ORB {5 USD, 2025-01-02}\n  Assets:Cash 0 USD\n",
        "2025-01-02 *\n  Assets:Stock 0 ORB {{5 USD}}\n  Assets:Cash 0 USD\n",
    ] {
        let s = from_text(&format!("{OPEN}{body}"));
        assert!(
            !s.valid,
            "Expected zero-unit costed posting to fail: {body}"
        );
        assert!(
            s.diagnostics.iter().any(|d| d.code == "cost.zero_units"),
            "Expected cost.zero_units for {body}, got {:?}",
            s.diagnostics
        );
    }
}

/// D-5: Chained pads (`pad A B`, `pad B Equity:Start`, `balance B 100`, `balance A 40`)
/// must converge cleanly so both balance assertions pass and double-entry holds.
#[test]
fn d5_chained_pads_converge_soundly() {
    let s = from_text(&format!(
        "{OPEN}\
         2025-01-02 pad Assets:A Assets:B\n\
         2025-01-02 pad Assets:B Equity:Start\n\
         2025-01-03 balance Assets:B 100 USD\n\
         2025-01-04 balance Assets:A 40 USD\n"
    ));
    assert!(s.valid, "Chained pads failed: {:?}", s.diagnostics);
    assert_eq!(s.balances["Assets:A"]["USD"], n("40"));
    assert_eq!(s.balances["Assets:B"]["USD"], n("100"));
    assert_eq!(s.balances["Equity:Start"]["USD"], n("-140"));
}

/// D-6: Self-pad (`pad A A`) must emit `pad.same_account` and must NOT generate
/// a bogus self-canceling P transaction.
#[test]
fn d6_self_pad_does_not_generate_transaction() {
    let s = from_text(&format!(
        "{OPEN}\
         2025-01-02 pad Assets:A Assets:A\n\
         2025-01-03 balance Assets:A 100 USD\n"
    ));
    assert!(!s.valid);
    assert!(s.diagnostics.iter().any(|d| d.code == "pad.same_account"));
    assert!(
        s.entries.iter().all(|e| !e.generated),
        "Self-pad must not generate a synthetic P transaction"
    );
}

/// D-7: Cost currency inference must inspect other postings in the same account
/// (e.g., brokerage account holding both stock and cash).
#[test]
fn d7_same_account_cost_currency_inference() {
    let s = from_text(&format!(
        "{OPEN}2025-01-02 * \"Brokerage buy\"\n  Assets:Brokerage 4 ORB {{5}}\n  Assets:Brokerage -20 USD\n"
    ));
    assert!(
        s.valid,
        "Same-account cost currency inference failed: {:?}",
        s.diagnostics
    );
    assert_eq!(s.balances["Assets:Brokerage"]["ORB"], n("4"));
    assert_eq!(s.balances["Assets:Brokerage"]["USD"], n("-20"));
}

/// D-8: Decimal division by 1 must still round >28-digit numerators to 28 significant digits.
#[test]
fn d8_divide_by_one_rounds_to_28_digits() {
    let big = n("123456789012345678901234567890"); // 30 digits
    let res = divide(big, n("1"));
    assert_eq!(res, n("123456789012345678901234567900"));
}

/// D-9: Negative tolerance options must emit `option.value` and must NOT be installed
/// as active negative tolerances that break valid transactions.
#[test]
fn d9_negative_tolerance_options_ignored_after_diagnostic() {
    let s = from_text(&format!(
        "option \"inferred_tolerance_multiplier\" \"-1\"\noption \"inferred_tolerance_default\" \"USD:-0.5\"\n{OPEN}2025-01-02 * \"Exact transfer\"\n  Assets:Cash 10 USD\n  Equity:Start -10 USD\n"
    ));
    assert!(!s.valid);
    assert!(s.diagnostics.iter().any(|d| d.code == "option.value"));
    assert!(
        s.diagnostics
            .iter()
            .all(|d| d.code != "transaction.unbalanced"),
        "Negative tolerance must not cause spurious transaction.unbalanced: {:?}",
        s.diagnostics
    );
    assert_eq!(s.balances["Assets:Cash"]["USD"], n("10"));
}

/// D-10: Explicit `{*}` merge on same-sign acquisitions must merge lots into
/// a weighted average lot in both engine positions and report replay.
#[test]
fn d10_merge_star_on_same_sign_acquisition() {
    let s = from_text(&format!(
        "{OPEN}\
         2025-01-02 * \"Buy 1\"\n  Assets:Stock 2 ORB {{10 USD}}\n  Assets:Cash -20 USD\n\
         2025-01-03 * \"Buy 2 merge\"\n  Assets:Stock 2 ORB {{20 USD, *}}\n  Assets:Cash -40 USD\n"
    ));
    assert!(s.valid, "{:?}", s.diagnostics);
    let stock_lots: Vec<_> = s
        .positions
        .iter()
        .filter(|p| p.account == "Assets:Stock")
        .collect();
    assert_eq!(
        stock_lots.len(),
        1,
        "Expected 1 merged lot, got {:?}",
        stock_lots
    );
    assert_eq!(stock_lots[0].units.number, n("4"));
    assert_eq!(stock_lots[0].cost.as_ref().unwrap().number, n("15"));

    // Verify reports::build matches engine positions (including after subsequent full sale)
    let s2 = from_text(&format!(
        "{OPEN}\
         2025-01-02 * \"Buy 1\"\n  Assets:Stock 2 ORB {{10 USD}}\n  Assets:Cash -20 USD\n\
         2025-01-03 * \"Buy 2 merge\"\n  Assets:Stock 2 ORB {{20 USD, *}}\n  Assets:Cash -40 USD\n\
         2025-01-04 * \"Sell merged\"\n  Assets:Stock -4 ORB {{15 USD}} @ 25 USD\n  Assets:Cash 100 USD\n  Income:Gain\n"
    ));
    assert!(s2.valid, "{:?}", s2.diagnostics);
    let full = reports::build(
        &s2,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Market,
            balance_only: false,
        },
    )
    .unwrap();
    assert!(
        full.balance_sheet.assets.total.cost_fallback.is_empty(),
        "Merged lot sale must leave no phantom lots in reports"
    );
}

/// D-11 (discovered by TLC): Under non-NONE booking, acquiring a costed lot against
/// an existing opposite-sign uncosted position of the same currency must be rejected.
#[test]
fn d11_rejects_costed_lot_against_opposite_uncosted_position() {
    let s = from_text(&format!(
        "{OPEN}\
         2025-01-02 * \"Uncosted transfer\"\n  Assets:Cash -2 USD\n  Assets:Stock 2 USD\n\
         2025-01-03 * \"Costed acquisition opposite to uncosted\"\n  Assets:Cash 2 USD {{10 ORB}}\n  Assets:Stock -20 ORB\n"
    ));
    assert!(
        !s.valid,
        "Expected costed acquisition against opposite uncosted balance to be rejected"
    );
    assert!(
        s.diagnostics.iter().any(|d| d.code == "booking.no_match"),
        "Expected booking.no_match, got {:?}",
        s.diagnostics
    );
    // Atomic rollback: Assets:Cash still holds only -2 USD
    assert_eq!(s.balances["Assets:Cash"]["USD"], n("-2"));
}

/// Additional edge cases: 3-hop chained pads, contradictory pad cycle termination,
/// inferred same-currency cost/price rejection, and `{*}` merge on LIFO/HIFO accounts.
#[test]
fn edge_cases_pad_chains_cycles_and_inferred_same_currency() {
    // 3-hop chained pad
    let s_chain = from_text(
        "\
2025-01-01 open Assets:A USD
2025-01-01 open Assets:B USD
2025-01-01 open Assets:C USD
2025-01-01 open Equity:Start USD
2025-01-02 pad Assets:A Assets:B
2025-01-02 pad Assets:B Assets:C
2025-01-02 pad Assets:C Equity:Start
2025-01-03 balance Assets:C 30 USD
2025-01-04 balance Assets:B 20 USD
2025-01-05 balance Assets:A 10 USD
",
    );
    assert!(
        s_chain.valid,
        "3-hop chained pads failed: {:?}",
        s_chain.diagnostics
    );
    assert_eq!(s_chain.balances["Assets:A"]["USD"], n("10"));
    assert_eq!(s_chain.balances["Assets:B"]["USD"], n("20"));
    assert_eq!(s_chain.balances["Assets:C"]["USD"], n("30"));
    assert_eq!(s_chain.balances["Equity:Start"]["USD"], n("-60"));

    // Contradictory pad cycle must terminate cleanly with balance.mismatch
    let s_cycle = from_text(&format!(
        "{OPEN}\
         2025-01-02 pad Assets:A Assets:B\n\
         2025-01-02 pad Assets:B Assets:A\n\
         2025-01-03 balance Assets:A 50 USD\n\
         2025-01-04 balance Assets:B 50 USD\n"
    ));
    assert!(!s_cycle.valid);
    assert!(
        s_cycle
            .diagnostics
            .iter()
            .any(|d| d.code == "balance.mismatch")
    );

    // Inferred same-currency cost (`5 USD {2}` + `-10 USD`) must be rejected
    let s_inf_cost = from_text(&format!(
        "{OPEN}2025-01-02 *\n  Assets:A 5 USD {{2}}\n  Assets:B -10 USD\n"
    ));
    assert!(!s_inf_cost.valid);
    assert!(
        s_inf_cost
            .diagnostics
            .iter()
            .any(|d| d.code == "cost.same_currency"),
        "{:?}",
        s_inf_cost.diagnostics
    );

    // Inferred same-currency price (`5 USD @` + `-10 USD`) must be rejected
    let s_inf_price = from_text(&format!(
        "{OPEN}2025-01-02 *\n  Assets:A 5 USD @\n  Assets:B -10 USD\n"
    ));
    assert!(!s_inf_price.valid);
    assert!(
        s_inf_price
            .diagnostics
            .iter()
            .any(|d| d.code == "price.same_currency"),
        "{:?}",
        s_inf_price.diagnostics
    );

    // `{*}` merge reduction on LIFO account must match reports::build identically
    let open_lifo = OPEN.replace("open Assets:Stock", "open Assets:Stock \"LIFO\"");
    let s_lifo_merge = from_text(&format!(
        "{open_lifo}\
         2025-01-02 * \"Buy 1\"\n  Assets:Stock 2 ORB {{10 USD}}\n  Assets:Cash -20 USD\n\
         2025-01-03 * \"Buy 2\"\n  Assets:Stock 2 ORB {{20 USD}}\n  Assets:Cash -40 USD\n\
         2025-01-04 * \"Sell half merged\"\n  Assets:Stock -2 ORB {{*}} @ 25 USD\n  Assets:Cash 50 USD\n  Income:Gain\n\
         2025-01-05 * \"Sell rest\"\n  Assets:Stock -2 ORB {{15 USD}} @ 25 USD\n  Assets:Cash 50 USD\n  Income:Gain\n"
    ));
    assert!(s_lifo_merge.valid, "{:?}", s_lifo_merge.diagnostics);
    let full = reports::build(
        &s_lifo_merge,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Cost,
            balance_only: false,
        },
    )
    .unwrap();
    let bal = reports::build(
        &s_lifo_merge,
        Query {
            currency: Some("USD".into()),
            as_of: Some(d(2025, 1, 31)),
            from: Some(d(2025, 1, 1)),
            interval: Interval::Month,
            basis: Basis::Cost,
            balance_only: true,
        },
    )
    .unwrap();
    assert_eq!(
        full.balance_sheet.assets.total.amount,
        bal.balance_sheet.assets.total.amount
    );
    assert!(
        full.balance_sheet
            .assets
            .rows
            .iter()
            .all(|r| r.account != "Assets:Stock")
    );
}

/// Deterministic PRNG (xorshift64) for reproducible property-based accounting verification.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, upper: usize) -> usize {
        (self.next() as usize) % upper
    }
}

/// Verify all structural, double-entry conservation, lot booking, and report consistency
/// invariants across a `Snapshot`.
fn assert_snapshot_invariants(s: &Snapshot, single_currency_only: bool, label: &str) {
    // 1. NoZeroLotsInEngine
    for p in &s.positions {
        assert!(
            !p.units.number.is_zero(),
            "[{label}] Zero-unit lot remained in positions: {p:?}"
        );
    }

    // 2. BalancesMatchPositions
    let mut recomputed = std::collections::BTreeMap::<
        SharedStr,
        std::collections::BTreeMap<SharedStr, Decimal>,
    >::new();
    for p in &s.positions {
        let entry = recomputed
            .entry(p.account.clone())
            .or_default()
            .entry(p.units.currency.clone())
            .or_insert_with(Decimal::zero);
        *entry += &p.units.number;
    }
    assert_eq!(
        s.balances, recomputed,
        "[{label}] Snapshot.balances diverged from Snapshot.positions"
    );

    // 3. StrictNoMixedSignLots (for non-NONE accounts, never hold opposite-sign costed lots)
    let mut by_acct = std::collections::BTreeMap::<&str, Vec<&Position>>::new();
    for p in &s.positions {
        by_acct.entry(p.account.as_str()).or_default().push(p);
    }
    for (acct, lots) in &by_acct {
        let method = s
            .accounts
            .get(*acct)
            .map_or("STRICT", |a| a.booking.as_str());
        if method != "NONE" {
            for i in 0..lots.len() {
                for j in (i + 1)..lots.len() {
                    if lots[i].units.currency == lots[j].units.currency
                        && lots[i].cost.is_some()
                        && lots[j].cost.is_some()
                    {
                        assert_eq!(
                            lots[i].units.number.is_negative(),
                            lots[j].units.number.is_negative(),
                            "[{label}] Non-NONE account {acct} holds mixed-sign costed lots: {:?} vs {:?}",
                            lots[i],
                            lots[j]
                        );
                    }
                }
            }
        }
    }

    // 4. SingleCurrencyConservation & AccountingEquation
    if single_currency_only {
        let mut currency_sums = std::collections::BTreeMap::<SharedStr, Decimal>::new();
        for acct_map in s.balances.values() {
            for (cur, amt) in acct_map {
                let entry = currency_sums
                    .entry(cur.clone())
                    .or_insert_with(Decimal::zero);
                *entry += amt;
            }
        }
        for (cur, total) in &currency_sums {
            assert!(
                total.is_zero(),
                "[{label}] Double-entry conservation violated for {cur}: sum = {total}"
            );
        }
    }

    // 5. ReportMatchesBalanceOnly (both Market and Cost basis) for valid ledgers
    if s.valid {
        for basis in [Basis::Market, Basis::Cost] {
            let full = reports::build(
                s,
                Query {
                    currency: Some("USD".into()),
                    as_of: Some(d(2025, 12, 31)),
                    from: Some(d(2025, 1, 1)),
                    interval: Interval::Month,
                    basis,
                    balance_only: false,
                },
            )
            .unwrap();
            let bal = reports::build(
                s,
                Query {
                    currency: Some("USD".into()),
                    as_of: Some(d(2025, 12, 31)),
                    from: Some(d(2025, 1, 1)),
                    interval: Interval::Month,
                    basis,
                    balance_only: true,
                },
            )
            .unwrap();
            assert_eq!(
                full.balance_sheet.assets.total.amount, bal.balance_sheet.assets.total.amount,
                "[{label}] {basis:?} assets mismatch between full and balance_only"
            );
            assert_eq!(
                full.balance_sheet.liabilities.total.amount,
                bal.balance_sheet.liabilities.total.amount,
                "[{label}] {basis:?} liabilities mismatch between full and balance_only"
            );
            assert_eq!(
                full.balance_sheet.net_worth.amount, bal.balance_sheet.net_worth.amount,
                "[{label}] {basis:?} net_worth mismatch between full and balance_only"
            );
            assert_eq!(
                full.balance_sheet.assets.total.cost_fallback,
                bal.balance_sheet.assets.total.cost_fallback,
                "[{label}] {basis:?} cost_fallback mismatch between full and balance_only"
            );
        }
    }
}

fn position_tuples(positions: &[Position]) -> Vec<(&str, &str, &Decimal, Option<&Cost>)> {
    positions
        .iter()
        .map(|p| {
            (
                p.account.as_str(),
                p.units.currency.as_str(),
                &p.units.number,
                p.cost.as_deref(),
            )
        })
        .collect()
}

/// Property-based verification over 150 randomized multi-account, multi-booking-method
/// ledgers checking double-entry conservation, lot booking soundness, report equivalence,
/// and atomic rollback under injected invalid transactions.
#[test]
fn property_double_entry_lots_reports_and_atomic_rollback() {
    let mut rng = Rng(0x5EED_C0DE_2025_0001);
    let methods = [
        "STRICT",
        "FIFO",
        "LIFO",
        "HIFO",
        "AVERAGE",
        "STRICT_WITH_SIZE",
    ];
    let accounts = [
        "Assets:Cash",
        "Assets:Bank",
        "Liabilities:Card",
        "Equity:Start",
        "Income:Salary",
        "Expenses:Food",
    ];

    // Part A: 75 single-currency ledgers (exact double-entry conservation + AccountingEquation)
    for trial in 0..75 {
        let mut text = String::from(
            "\
2025-01-01 open Assets:Cash USD
2025-01-01 open Assets:Bank USD
2025-01-01 open Liabilities:Card USD
2025-01-01 open Equity:Start USD
2025-01-01 open Income:Salary USD
2025-01-01 open Expenses:Food USD
",
        );
        let n_tx = 5 + rng.range(20);
        for t in 0..n_tx {
            let day = 2 + (t % 25);
            let a1 = accounts[rng.range(accounts.len())];
            let a2 = accounts[rng.range(accounts.len())];
            let amt = 1 + rng.range(500);
            if rng.range(2) == 0 {
                text.push_str(&format!(
                    "2025-01-{day:02} * \"tx {t}\"\n  {a1} {amt} USD\n  {a2} -{amt} USD\n"
                ));
            } else {
                text.push_str(&format!(
                    "2025-01-{day:02} * \"tx {t}\"\n  {a1} {amt} USD\n  {a2}\n"
                ));
            }
        }
        let s = from_text(&text);
        assert!(
            s.valid,
            "single-cur trial {trial} failed: {:?}",
            s.diagnostics
        );
        assert_snapshot_invariants(&s, true, &format!("single_cur_{trial}"));

        // Atomic rollback check: appending an invalid transaction must never alter balances/positions
        let bad_cases = [
            "2025-02-01 * \"unbalanced\"\n  Assets:Cash 10 USD\n  Expenses:Food -9 USD\n",
            "2025-02-01 * \"same cur price\"\n  Assets:Cash 5 USD @ 2 USD\n  Expenses:Food -10 USD\n",
            "2025-02-01 * \"same cur cost\"\n  Assets:Cash 5 USD {2 USD}\n  Expenses:Food -10 USD\n",
        ];
        let bad = bad_cases[trial % bad_cases.len()];
        let s_bad = from_text(&format!("{text}{bad}"));
        assert!(!s_bad.valid);
        assert_eq!(
            s_bad.balances, s.balances,
            "AtomicRollback failed on single_cur_{trial}"
        );
        assert_eq!(
            position_tuples(&s_bad.positions),
            position_tuples(&s.positions),
            "AtomicRollback positions failed on single_cur_{trial}"
        );
    }

    // Part B: 75 multi-currency lot-booking ledgers across ALL booking methods
    for trial in 0..75 {
        let method = methods[trial % methods.len()];
        let mut text = format!(
            "\
2025-01-01 open Assets:Cash USD
2025-01-01 open Assets:Stock ORB \"{method}\"
2025-01-01 open Equity:Start USD
2025-01-01 open Income:Gain USD
2025-01-01 * \"Seed\"\n  Assets:Cash 100000 USD\n  Equity:Start\n"
        );
        let mut held: usize = 0;
        let n_ops = 4 + rng.range(12);
        for op in 0..n_ops {
            let day = 2 + (op % 25);
            let do_sell = held > 0 && rng.range(3) == 0;
            if do_sell {
                let qty = if method == "STRICT" || method == "STRICT_WITH_SIZE" {
                    // Full liquidation is always unambiguous under STRICT
                    held
                } else {
                    1 + rng.range(held)
                };
                let sale_price = 5 + rng.range(30);
                let proceeds = qty * sale_price;
                held -= qty;
                text.push_str(&format!(
                    "2025-01-{day:02} * \"sell {op}\"\n  Assets:Stock -{qty} ORB {{}} @ {sale_price} USD\n  Assets:Cash {proceeds} USD\n  Income:Gain\n"
                ));
            } else {
                let qty = 1 + rng.range(6);
                let cost = 5 + rng.range(25);
                held += qty;
                if rng.range(3) == 0 {
                    let total = qty * cost + (rng.range(3)); // may be non-terminating like /3 or /6!
                    text.push_str(&format!(
                        "2025-01-{day:02} * \"buy total {op}\"\n  Assets:Stock {qty} ORB {{{{{total} USD}}}}\n  Assets:Cash -{total} USD\n"
                    ));
                } else if rng.range(4) == 0 && method != "NONE" {
                    let total = qty * cost;
                    text.push_str(&format!(
                        "2025-01-{day:02} * \"buy merge {op}\"\n  Assets:Stock {qty} ORB {{{cost} USD, *}}\n  Assets:Cash -{total} USD\n"
                    ));
                } else {
                    let total = qty * cost;
                    text.push_str(&format!(
                        "2025-01-{day:02} * \"buy {op}\"\n  Assets:Stock {qty} ORB {{{cost} USD}}\n  Assets:Cash -{total} USD\n"
                    ));
                }
            }
        }
        let s = from_text(&text);
        assert!(
            s.valid,
            "lot trial {trial} ({method}) failed: {:?}\n{text}",
            s.diagnostics
        );
        assert_snapshot_invariants(&s, false, &format!("lots_{method}_{trial}"));

        // Verify held ORB units match exact tracked quantity
        let actual_orb = s
            .balances
            .get("Assets:Stock")
            .and_then(|m| m.get("ORB"))
            .cloned()
            .unwrap_or_else(Decimal::zero);
        assert_eq!(
            actual_orb,
            Decimal::from(held as i64),
            "LotUnitConservation failed on lot trial {trial} ({method})"
        );

        // Atomic rollback check: over-selling more than held must fail without mutating lots
        let over = held + 5;
        let bad_sell = format!(
            "2025-02-01 * \"over-sell\"\n  Assets:Stock -{over} ORB {{}} @ 10 USD\n  Assets:Cash {} USD\n  Income:Gain\n",
            over * 10
        );
        let s_bad = from_text(&format!("{text}{bad_sell}"));
        assert!(!s_bad.valid);
        assert_eq!(s_bad.balances, s.balances);
        assert_eq!(
            position_tuples(&s_bad.positions),
            position_tuples(&s.positions)
        );
    }
}

fn assert_snapshots_equivalent(inc: &Snapshot, full: &Snapshot, context: &str) {
    assert_eq!(inc.valid, full.valid, "{context}: valid mismatch");
    assert_eq!(inc.revision, full.revision, "{context}: revision mismatch");
    assert_eq!(inc.files, full.files, "{context}: files mismatch");
    assert_eq!(inc.balances, full.balances, "{context}: balances mismatch");
    assert_eq!(
        position_tuples(&inc.positions),
        position_tuples(&full.positions),
        "{context}: positions mismatch"
    );
    assert_eq!(
        inc.accounts.keys().collect::<Vec<_>>(),
        full.accounts.keys().collect::<Vec<_>>(),
        "{context}: account keys mismatch"
    );
    assert_eq!(
        inc.entries.len(),
        full.entries.len(),
        "{context}: entry count mismatch"
    );
    for (i, (ie, fe)) in inc.entries.iter().zip(full.entries.iter()).enumerate() {
        assert_eq!(ie.date, fe.date, "{context}: entry {i} date mismatch");
        assert_eq!(ie.id, fe.id, "{context}: entry {i} id mismatch");
        assert_eq!(
            ie.directive.kind(),
            fe.directive.kind(),
            "{context}: entry {i} kind mismatch"
        );
        if let (
            Directive::Transaction { postings: ip, .. },
            Directive::Transaction { postings: fp, .. },
        ) = (&ie.directive, &fe.directive)
        {
            assert_eq!(ip.len(), fp.len(), "{context}: entry {i} postings len");
            for (pi, (a, b)) in ip.iter().zip(fp.iter()).enumerate() {
                assert_eq!(a.account, b.account, "{context}: entry {i} p{pi} account");
                assert_eq!(a.units, b.units, "{context}: entry {i} p{pi} units");
                assert_eq!(a.cost, b.cost, "{context}: entry {i} p{pi} cost");
                assert_eq!(a.price, b.price, "{context}: entry {i} p{pi} price");
                assert_eq!(
                    a.inferred, b.inferred,
                    "{context}: entry {i} p{pi} inferred"
                );
            }
        }
    }
    fn diag_key(d: &Diagnostic) -> (&str, &str, &str, u32, u32) {
        (
            d.code.as_str(),
            d.message.as_str(),
            d.source.file.as_str(),
            d.source.line,
            d.source.column,
        )
    }
    assert_eq!(
        inc.diagnostics.iter().map(diag_key).collect::<Vec<_>>(),
        full.diagnostics.iter().map(diag_key).collect::<Vec<_>>(),
        "{context}: diagnostics mismatch"
    );
}

/// OPT-4 equivalence verification: `engine::evaluate_incremental` must match full `engine::evaluate`
/// bit-for-bit across late edits (checkpoint hit), backdated edits (checkpoint rollback),
/// option/config invalidation, new/removed Open directives, Pad fallback, and syntax errors.
#[test]
fn opt4_incremental_checkpoint_matches_full_evaluate() {
    use pinto::engine::{EvalCache, evaluate, evaluate_incremental};

    let build_ledger = |extra_opt: &str,
                        extra_open: &str,
                        early_cost: i64,
                        late_amt: i64,
                        extra_tail: &str|
     -> String {
        let mut s = format!(
            "option \"operating_currency\" \"USD\"\n\
             {extra_opt}\
             2020-01-01 open Assets:Cash USD\n\
             2020-01-01 open Assets:Stock \"FIFO\"\n\
             2020-01-01 open Expenses:Food USD\n\
             2020-01-01 open Income:Salary USD\n\
             2020-01-01 open Income:Gain USD\n\
             2020-01-01 open Equity:Start USD\n\
             {extra_open}\
             2020-01-02 * \"Seed\"\n  Assets:Cash 50000 USD\n  Equity:Start\n\
             2020-01-05 * \"Buy initial lot\"\n  Assets:Stock 10 ORB {{{early_cost} USD}}\n  Assets:Cash\n"
        );
        for year in 2020..=2024 {
            for month in 1..=12 {
                let amt = 50 + (year - 2020) * 10 + month;
                s.push_str(&format!(
                    "{year}-{month:02}-10 * \"Monthly food\"\n  Expenses:Food {amt}.00 USD\n  Assets:Cash\n"
                ));
            }
        }
        s.push_str(&format!(
            "2025-01-15 * \"Late purchase\"\n  Expenses:Food {late_amt}.00 USD\n  Assets:Cash\n\
             2025-01-20 * \"Sell lot\"\n  Assets:Stock -5 ORB {{}} @ 25 USD\n  Assets:Cash 125 USD\n  Income:Gain\n\
             {extra_tail}"
        ));
        s
    };

    let mut cache = EvalCache::default();
    let mut prev: Option<Snapshot> = None;

    let scenarios: Vec<(&str, String)> = vec![
        ("initial", build_ledger("", "", 10, 42, "")),
        // Late edit: hits deep checkpoint!
        ("late_edit", build_ledger("", "", 10, 99, "")),
        // Another late edit with an error: still hits checkpoint!
        (
            "late_error",
            build_ledger(
                "",
                "",
                10,
                99,
                "2025-02-01 * \"Unbalanced\"\n  Expenses:Food 10 USD\n  Assets:Cash -5 USD\n",
            ),
        ),
        // Recover from error: still hits checkpoint!
        ("late_recover", build_ledger("", "", 10, 77, "")),
        // Backdated 2020 lot cost change: rolls back to earliest valid checkpoint / 0!
        ("backdated_lot", build_ledger("", "", 15, 77, "")),
        // Global option change: full invalidation!
        (
            "option_change",
            build_ledger(
                "option \"account_rounding\" \"Rounding\"\noption \"default_tolerance\" \"USD:0.01\"\n",
                "2020-01-01 open Equity:Rounding USD\n",
                15,
                77,
                "2025-02-05 * \"Tiny residual\"\n  Expenses:Food 10.004 USD\n  Assets:Cash -10.00 USD\n",
            ),
        ),
        // Add new Open directive (changes declared set): full invalidation!
        (
            "declared_change",
            build_ledger("", "2020-01-01 open Expenses:Travel USD\n", 15, 77, ""),
        ),
        // Introduce Pad directive: falls back to full evaluate and clears checkpoints!
        (
            "pad_fallback",
            build_ledger(
                "",
                "",
                15,
                77,
                "2025-02-01 pad Assets:Cash Equity:Start\n2025-02-02 balance Assets:Cash 60000 USD\n",
            ),
        ),
        // Remove Pad directive: rebuilds checkpoints cleanly!
        ("post_pad_rebuild", build_ledger("", "", 15, 88, "")),
    ];

    for (idx, (name, text)) in scenarios.iter().enumerate() {
        let rev = format!("rev-{idx}");
        let parsed_inc = pinto::syntax::parse("main.beancount", text);
        let parsed_full = pinto::syntax::parse("main.beancount", text);
        let files = vec![SharedStr::from("main.beancount")];
        let snap_inc = evaluate_incremental(
            &mut cache,
            prev.as_ref(),
            parsed_inc,
            files.clone(),
            rev.clone(),
        );
        let snap_full = evaluate(parsed_full, files, rev);
        assert_snapshots_equivalent(&snap_inc, &snap_full, name);
        if *name == "initial" || *name == "late_edit" || *name == "post_pad_rebuild" {
            assert!(
                cache.checkpoint_count() > 0,
                "{name}: expected date-boundary checkpoints to be populated"
            );
        }
        prev = Some(snap_inc);
    }
}

/// OPT-4 Deterministic Simulation Testing (DST) for filesystem reload races & multi-file
/// include/document graph mutations: verifies `loader::Cache + engine::EvalCache` equals
/// fresh cold `loader::load` at EVERY step across 25 scripted create/edit/delete/rename/error/doc transitions.
#[test]
fn opt4_dst_cached_reload_matches_fresh_load_across_graph_mutations() {
    use pinto::{
        engine::{EvalCache, evaluate_incremental},
        loader::{Cache, load},
    };
    use std::{fs, time::SystemTime};

    let unique = format!(
        "pinto-dst-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = std::env::temp_dir().join(unique);
    let tx_dir = root.join("tx");
    let docs_dir = root.join("docs/Assets/Cash");
    fs::create_dir_all(&tx_dir).unwrap();
    fs::create_dir_all(&docs_dir).unwrap();

    let main_path = root.join("main.beancount");
    let write_main = |extra_opt: &str| {
        fs::write(
            &main_path,
            format!(
                "option \"operating_currency\" \"USD\"\n\
                 option \"documents\" \"docs\"\n\
                 {extra_opt}\
                 include \"tx/*.beancount\"\n\
                 2020-01-01 open Assets:Cash USD\n\
                 2020-01-01 open Assets:Stock \"FIFO\"\n\
                 2020-01-01 open Expenses:Food USD\n\
                 2020-01-01 open Income:Gain USD\n\
                 2020-01-01 open Equity:Start USD\n\
                 2020-01-02 * \"Seed\"\n  Assets:Cash 10000 USD\n  Equity:Start\n"
            ),
        )
        .unwrap();
    };
    write_main("");

    // Seed initial multi-year files so checkpoints are active.
    for year in 2021..=2024 {
        let mut content = String::new();
        for m in 1..=6 {
            content.push_str(&format!(
                "{year}-{m:02}-10 * \"Y{year}M{m}\"\n  Expenses:Food 20.00 USD\n  Assets:Cash\n"
            ));
        }
        fs::write(tx_dir.join(format!("{year}.beancount")), content).unwrap();
    }

    let mut loader_cache = Cache::default();
    let mut eval_cache = EvalCache::default();
    let mut prev_snap: Option<Snapshot> = None;

    let mut verify_step = |step: &str, expect_changed: bool| {
        let prev_rev = prev_snap
            .as_ref()
            .map(|s| s.revision.as_str())
            .unwrap_or("");
        let changed = loader_cache.read_if_changed(&main_path, prev_rev);
        assert_eq!(
            changed.is_some(),
            expect_changed,
            "DST step {step}: read_if_changed expected changed={expect_changed}"
        );
        if let Some(loaded) = changed {
            let snap = evaluate_incremental(
                &mut eval_cache,
                prev_snap.as_ref(),
                loaded.parsed,
                loaded.files,
                loaded.revision,
            );
            prev_snap = Some(snap);
        }
        let fresh = load(&main_path);
        let current = prev_snap.as_ref().expect("snapshot populated");
        assert_snapshots_equivalent(current, &fresh, step);
    };

    verify_step("01_initial_load", true);
    verify_step("02_unchanged_poll", false);

    // 03: Add new 2025 file matched by glob
    let f2025 = tx_dir.join("2025.beancount");
    fs::write(
        &f2025,
        "2025-01-05 * \"Buy\"\n  Assets:Stock 10 ORB {12 USD}\n  Assets:Cash\n",
    )
    .unwrap();
    verify_step("03_add_2025_file", true);
    verify_step("04_unchanged_after_add", false);

    // 05: Edit 2025 file (checkpoint hit)
    fs::write(
        &f2025,
        "2025-01-05 * \"Buy\"\n  Assets:Stock 10 ORB {12 USD}\n  Assets:Cash\n\
         2025-01-12 * \"Sell\"\n  Assets:Stock -4 ORB {} @ 18 USD\n  Assets:Cash 72 USD\n  Income:Gain\n",
    )
    .unwrap();
    verify_step("05_edit_2025_sell", true);

    // 06: Introduce syntax error in 2025
    fs::write(&f2025, "2025-01-05 * \"Broken\n  Assets:Cash 10\n").unwrap();
    verify_step("06_syntax_error", true);

    // 07: Recover 2025
    fs::write(
        &f2025,
        "2025-01-05 * \"Buy\"\n  Assets:Stock 10 ORB {12 USD}\n  Assets:Cash\n",
    )
    .unwrap();
    verify_step("07_recover_2025", true);

    // 08: Rename 2025 -> 2025b
    let f2025b = tx_dir.join("2025b.beancount");
    fs::rename(&f2025, &f2025b).unwrap();
    verify_step("08_rename_file", true);

    // 09: Add discovered document file
    let doc_file = docs_dir.join("2025-01-15.receipt.pdf");
    fs::write(&doc_file, b"%PDF-1.4\n").unwrap();
    verify_step("09_add_document", true);

    // 10: Remove discovered document file
    fs::remove_file(&doc_file).unwrap();
    verify_step("10_remove_document", true);

    // 11: Backdated edit to 2021 file (checkpoint rollback)
    fs::write(
        tx_dir.join("2021.beancount"),
        "2021-01-10 * \"Edited 2021\"\n  Expenses:Food 99.00 USD\n  Assets:Cash\n",
    )
    .unwrap();
    verify_step("11_backdated_edit_2021", true);

    // 12: Change global option in main
    write_main("option \"default_tolerance\" \"USD:0.01\"\n");
    verify_step("12_global_option_change", true);

    // 13: Delete 2025b file
    fs::remove_file(&f2025b).unwrap();
    verify_step("13_delete_file", true);
    verify_step("14_final_unchanged_poll", false);

    let _ = fs::remove_dir_all(&root);
}

/// OPT-7 security & parser verification: exhaustive adversarial checks on
/// `web::validate_host_origin`, `web::is_valid_upload_filename`, and `syntax::date`.
#[test]
fn opt7_security_host_origin_upload_and_date_parser_proofs() {
    use pinto::web::{extract_valid_hostname, is_valid_upload_filename, validate_host_origin};

    let allowed = vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
    ];

    // Valid loopback hosts & same-origin headers
    for (host, origin) in [
        ("localhost", None),
        ("localhost:8080", Some("http://localhost:8080")),
        ("LOCALHOST:8080", Some("https://LOCALHOST:8080")),
        ("127.0.0.1:3000", Some("http://127.0.0.1:3000")),
        ("[::1]", Some("http://[::1]")),
        ("[::1]:8080", Some("http://[::1]:8080")),
    ] {
        assert_eq!(
            validate_host_origin(&allowed, host, origin),
            None,
            "expected allow for host={host:?} origin={origin:?}"
        );
    }

    // Adversarial Host bypass attempts (must ALL fail with http.host!)
    for bad_host in [
        "",
        "evil.com",
        "localhost.evil.com",
        "[::1]evil.com",
        "[::1",
        "[[::1]",
        "[::1]:notaport",
        "[::1]:99999",
        "localhost:notaport",
        "localhost:80@evil.com",
        "localhost:80:80",
        "localhost:",
        "localhost/path",
        "localhost\r\nX-Injected: 1",
        "127.0.0.1:65536",
    ] {
        let res = validate_host_origin(&allowed, bad_host, None);
        assert_eq!(
            res.map(|(c, _)| c),
            Some("http.host"),
            "expected http.host rejection for bad_host={bad_host:?}, extract={:?}",
            extract_valid_hostname(bad_host)
        );
    }

    // Adversarial Origin mismatches (must fail with http.origin!)
    for (host, bad_origin) in [
        ("localhost:8080", "http://evil.com"),
        ("localhost:8080", "http://localhost:8080.evil.com"),
        ("localhost:8080", "http://localhost:8080/"),
        ("localhost:8080", "ftp://localhost:8080"),
        ("localhost:8080", "null"),
        ("[::1]:8080", "http://[::1]:8081"),
    ] {
        let res = validate_host_origin(&allowed, host, Some(bad_origin));
        assert_eq!(
            res.map(|(c, _)| c),
            Some("http.origin"),
            "expected http.origin rejection for host={host:?} origin={bad_origin:?}"
        );
    }

    // Upload filename confinement checks
    for good in ["2025-01-01.receipt.pdf", "statement_Q1.csv", "a"] {
        assert!(is_valid_upload_filename(good), "expected valid: {good:?}");
    }
    let too_long = "a".repeat(201);
    for bad in [
        "",
        ".",
        "..",
        ".hidden",
        "../secret.txt",
        "dir/file.pdf",
        "dir\\file.pdf",
        "C:file.pdf",
        "file\0.pdf",
        "file\n.pdf",
        &too_long,
    ] {
        assert!(!is_valid_upload_filename(bad), "expected reject: {bad:?}");
    }

    // Date parser panic-freedom & calendar validity checks
    assert!(pinto::syntax::date("2024-02-29").is_some()); // leap year
    assert!(pinto::syntax::date("2025-02-29").is_none()); // non-leap year
    assert!(pinto::syntax::date("2000-02-29").is_some()); // divisible by 400
    assert!(pinto::syntax::date("1900-02-29").is_none()); // century non-leap
    assert!(pinto::syntax::date("2025-13-01").is_none());
    assert!(pinto::syntax::date("2025-00-01").is_none());
    assert!(pinto::syntax::date("2025-01-32").is_none());
    assert!(pinto::syntax::date("2025-01-00").is_none());
    // Panic-freedom over arbitrary byte patterns and lengths
    let mut rng = Rng(0xDEAD_BEEF_CAFE_BABE);
    for _ in 0..5_000 {
        let len = rng.range(16);
        let mut s = String::with_capacity(len);
        for _ in 0..len {
            let b = (rng.next() % 95) as u8 + 32;
            s.push(b as char);
        }
        let _ = pinto::syntax::date(&s);
    }
}
