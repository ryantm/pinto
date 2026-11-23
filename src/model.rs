use bigdecimal::BigDecimal;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Decimal = BigDecimal;
pub type Metadata = BTreeMap<String, Value>;
pub type Balances = BTreeMap<String, BTreeMap<String, Decimal>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub file: String,
    pub line: usize,
    pub column: usize,
}
impl Source {
    pub fn new(file: impl Into<String>, line: usize, column: usize) -> Self {
        Self {
            file: file.into(),
            line,
            column,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub source: Source,
}
impl Diagnostic {
    pub fn error(code: &str, message: impl Into<String>, source: &Source) -> Self {
        Self {
            severity: Severity::Error,
            code: code.into(),
            message: message.into(),
            source: source.clone(),
        }
    }
    pub fn warning(code: &str, message: impl Into<String>, source: &Source) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(code, message, source)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Amount {
    pub number: Decimal,
    pub currency: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmountSpec {
    pub number: Option<Decimal>,
    pub currency: Option<String>,
}
impl AmountSpec {
    pub fn complete(&self) -> Option<Amount> {
        Some(Amount {
            number: self.number.clone()?,
            currency: self.currency.clone()?,
        })
    }
}
impl From<Amount> for AmountSpec {
    fn from(a: Amount) -> Self {
        Self {
            number: Some(a.number),
            currency: Some(a.currency),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    String(String),
    Account(String),
    Currency(String),
    Date(NaiveDate),
    Tag(String),
    Bool(bool),
    Number(Decimal),
    Amount(Amount),
    Null,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostSpec {
    pub per: Option<Decimal>,
    pub total: Option<Decimal>,
    pub currency: Option<String>,
    pub date: Option<NaiveDate>,
    pub label: Option<String>,
    pub merge: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceSpec {
    pub amount: AmountSpec,
    pub total: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Posting {
    pub source: Source,
    pub flag: Option<String>,
    pub account: String,
    pub units: AmountSpec,
    pub cost: Option<CostSpec>,
    pub price: Option<PriceSpec>,
    pub metadata: Metadata,
    pub inferred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Directive {
    Open {
        account: String,
        currencies: Vec<String>,
        booking: Option<String>,
    },
    Close {
        account: String,
    },
    Commodity {
        currency: String,
    },
    Transaction {
        flag: String,
        payee: Option<String>,
        narration: String,
        postings: Vec<Posting>,
    },
    Balance {
        account: String,
        amount: Amount,
        tolerance: Option<Decimal>,
    },
    Pad {
        account: String,
        source_account: String,
    },
    Note {
        account: String,
        comment: String,
    },
    Document {
        account: String,
        path: String,
    },
    Price {
        currency: String,
        amount: Amount,
    },
    Event {
        name: String,
        value: String,
    },
    Query {
        name: String,
        query: String,
    },
    Custom {
        name: String,
        values: Vec<Value>,
    },
}
impl Directive {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Open { .. } => "open",
            Self::Close { .. } => "close",
            Self::Commodity { .. } => "commodity",
            Self::Transaction { .. } => "transaction",
            Self::Balance { .. } => "balance",
            Self::Pad { .. } => "pad",
            Self::Note { .. } => "note",
            Self::Document { .. } => "document",
            Self::Price { .. } => "price",
            Self::Event { .. } => "event",
            Self::Query { .. } => "query",
            Self::Custom { .. } => "custom",
        }
    }
    pub fn accounts(&self) -> Vec<&str> {
        match self {
            Self::Transaction { postings, .. } => {
                postings.iter().map(|p| p.account.as_str()).collect()
            }
            Self::Open { account, .. }
            | Self::Close { account }
            | Self::Balance { account, .. }
            | Self::Note { account, .. }
            | Self::Document { account, .. } => vec![account],
            Self::Pad {
                account,
                source_account,
            } => vec![account, source_account],
            _ => vec![],
        }
    }
    pub fn order(&self) -> u8 {
        match self {
            Self::Open { .. } => 0,
            Self::Balance { .. } => 1,
            Self::Pad { .. } => 2,
            Self::Close { .. } => 3,
            Self::Transaction { .. } => 5,
            _ => 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub source: Source,
    pub date: NaiveDate,
    pub metadata: Metadata,
    pub tags: BTreeSet<String>,
    pub links: BTreeSet<String>,
    pub generated: bool,
    #[serde(flatten)]
    pub directive: Directive,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Control {
    Option {
        name: String,
        value: String,
    },
    Include {
        pattern: String,
    },
    Plugin {
        module: String,
        config: Option<String>,
    },
    PushTag {
        tag: String,
    },
    PopTag {
        tag: String,
    },
    PushMeta {
        key: String,
        value: Value,
    },
    PopMeta {
        key: String,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Configuration {
    pub source: Source,
    #[serde(flatten)]
    pub control: Control,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Parsed {
    pub entries: Vec<Entry>,
    pub configuration: Vec<Configuration>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost {
    pub number: Decimal,
    pub currency: String,
    pub date: NaiveDate,
    pub label: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    pub account: String,
    pub units: Amount,
    pub cost: Option<Cost>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub opened: NaiveDate,
    pub closed: Option<NaiveDate>,
    pub currencies: Vec<String>,
    pub booking: String,
    pub metadata: Metadata,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub revision: String,
    pub valid: bool,
    pub files: Vec<String>,
    pub entries: Vec<Entry>,
    pub configuration: Vec<Configuration>,
    pub diagnostics: Vec<Diagnostic>,
    pub accounts: BTreeMap<String, Account>,
    pub balances: Balances,
    pub positions: Vec<Position>,
    pub options: BTreeMap<String, Vec<String>>,
}
impl Snapshot {
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }
}

/// Decimal division uses the reference format's conventional 28 significant digits.
/// Literal input remains arbitrary precision; arithmetic contexts are explicit.
pub fn divide(numerator: Decimal, denominator: Decimal) -> Decimal {
    let value = numerator / denominator;
    if value.digits() > 28 {
        value
            .with_precision_round(
                std::num::NonZeroU64::new(28).expect("nonzero"),
                bigdecimal::RoundingMode::HalfEven,
            )
            .normalized()
    } else {
        value
    }
}

/// Round an intermediate result to the conventional decimal arithmetic context.
pub fn context(value: Decimal) -> Decimal {
    if value.digits() > 28 {
        value.with_precision_round(
            std::num::NonZeroU64::new(28).expect("nonzero"),
            bigdecimal::RoundingMode::HalfEven,
        )
    } else {
        value
    }
}
