use pinto::{model::*, syntax};

#[test]
fn every_directive_and_metadata_type() {
    let text = r#"
option "title" "Invented ledger"
include "entries/*.bean"
plugin "example.extension" "configuration"
pushtag #example
pushmeta region: "Moon"
2023/01/01 open Assets:Demo USD,EUR "FIFO"
  note: "First\nsecond"
  owner: Assets:Demo
  symbol: USD
  when: 2023-01-01
  tag: #demo
  yes: TRUE
  empty:
  value: (2 + 3) / 2
  amount: 7.50 USD
2023-01-01 commodity TEST.A
2023-01-01 pad Assets:Demo Equity:Initial
2023-01-02 balance Assets:Demo 19.00 ~ 0.01 USD
2023-01-03 txn "Demo" | "Invented" #extra ^reference
  ! Assets:Demo -1,000.25 USD @@ (500 * 2) EUR
    detail: "posting"
  Assets:Other 2 TEST.A {4 # 2 USD, 2023-01-01, "blue", *} @ 8 USD
  Equity:Initial
2023-01-04 note Assets:Demo "Note" #tag ^link
2023-01-04 document Assets:Demo "imaginary.pdf" #tag ^link
2023-01-04 event "place" "Moon"
2023-01-04 query "demo" "SELECT
  account"
2023-01-04 custom "budget" "monthly" TRUE 4.50 USD 3 2023-01-01 Assets:Demo
2023-01-04 price TEST.A 6 USD
2023-01-05 close Assets:Demo
popmeta region:
poptag #example
"#;
    let parsed = syntax::parse("synthetic.bean", text);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.entries.len(), 12);
    let open = &parsed.entries[0];
    assert_eq!(open.metadata["region"], Value::String("Moon".into()));
    assert_eq!(open.metadata["empty"], Value::Null);
    let Directive::Transaction { postings, .. } = &parsed.entries[4].directive else {
        panic!("transaction")
    };
    assert_eq!(
        postings[0].metadata["detail"],
        Value::String("posting".into())
    );
    assert_eq!(postings[1].cost.as_ref().unwrap().total, Some(2.into()));
}

#[test]
fn arithmetic_precedence_and_unicode() {
    let p = syntax::parse(
        "test",
        "2024-02-01 * \"水\"\n  Assets:Épargne -(2 + 3) * 4 / 2 USD\n  Equity:Start\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    let Directive::Transaction { postings, .. } = &p.entries[0].directive else {
        panic!()
    };
    assert_eq!(postings[0].units.number, Some((-10).into()));
}
#[test]
fn malformed_input_is_diagnostic_and_recovers() {
    for text in [
        "2024-02-30 open Assets:A",
        "2024-01-01 balance Assets:A 2 / 0 USD",
        "2024-01-01 open Assets:lower",
        "2024-01-01 * \"unterminated",
    ] {
        assert!(
            !syntax::parse("test", text).diagnostics.is_empty(),
            "{text}"
        );
    }
    let p = syntax::parse(
        "test",
        "2024-01-01 balance Assets:A 5 USD garbage\n2024-01-02 open Assets:B\n",
    );
    assert_eq!(p.entries.len(), 1);
    assert!(!p.diagnostics.is_empty());
}
#[test]
fn stack_nesting_and_comments() {
    let p = syntax::parse(
        "test",
        "* heading\npushmeta test: 1\npushmeta test: 2\npushtag #one\n2024-01-01 * \"A;B\" ; comment\npopmeta test:\n2024-01-02 *\npopmeta test:\npoptag #one\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    assert_eq!(p.entries[0].metadata["test"], Value::Number(2.into()));
    assert_eq!(p.entries[1].metadata["test"], Value::Number(1.into()));
    assert!(p.entries[1].tags.contains("one"));
}

#[test]
fn compound_cost_without_spaces_and_custom_flags() {
    let p = syntax::parse(
        "test",
        "2024-01-01 % \"Invented\"\n  Assets:Stock 4 ORB {5#2 USD}\n  Equity:Start\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    let Directive::Transaction { flag, postings, .. } = &p.entries[0].directive else {
        panic!()
    };
    assert_eq!(flag, "%");
    assert_eq!(postings[0].cost.as_ref().unwrap().total, Some(2.into()));
}

#[test]
fn repeated_explicit_metadata_retains_first_override() {
    let p = syntax::parse(
        "test",
        "pushmeta region: \"outer\"\n2024-01-01 open Assets:Cash\n  region: \"inner\"\n  region: \"ignored\"\npopmeta region:\n",
    );
    assert_eq!(
        p.entries[0].metadata["region"],
        Value::String("inner".into())
    );
    assert!(
        p.diagnostics
            .iter()
            .any(|d| d.code == "syntax.duplicate_metadata")
    );
}
