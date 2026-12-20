pub use crate::decimal::{Decimal, context, divide};
use chrono::NaiveDate;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    borrow::{Borrow, Cow},
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt,
    hash::{BuildHasherDefault, Hasher},
    ops::{Deref, Index},
    sync::{Arc, LazyLock},
};

/// Compact reference-counted UTF-8 string (16 bytes, zero-copy clone).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SharedStr(Arc<str>);

static EMPTY_STR: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));

impl SharedStr {
    #[inline]
    pub fn empty() -> Self {
        Self(EMPTY_STR.clone())
    }
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for SharedStr {
    #[inline]
    fn default() -> Self {
        Self::empty()
    }
}

impl Deref for SharedStr {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for SharedStr {
    #[inline]
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<std::ffi::OsStr> for SharedStr {
    #[inline]
    fn as_ref(&self) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(&*self.0)
    }
}

impl AsRef<std::path::Path> for SharedStr {
    #[inline]
    fn as_ref(&self) -> &std::path::Path {
        std::path::Path::new(&*self.0)
    }
}

impl Borrow<str> for SharedStr {
    #[inline]
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SharedStr {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for SharedStr {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl From<&str> for SharedStr {
    #[inline]
    fn from(s: &str) -> Self {
        if s.is_empty() {
            Self::empty()
        } else {
            Self(Arc::from(s))
        }
    }
}

impl From<String> for SharedStr {
    #[inline]
    fn from(s: String) -> Self {
        if s.is_empty() {
            Self::empty()
        } else {
            Self(Arc::from(s))
        }
    }
}

impl From<Box<str>> for SharedStr {
    #[inline]
    fn from(s: Box<str>) -> Self {
        if s.is_empty() {
            Self::empty()
        } else {
            Self(Arc::from(s))
        }
    }
}

impl From<Arc<str>> for SharedStr {
    #[inline]
    fn from(s: Arc<str>) -> Self {
        Self(s)
    }
}

impl From<Cow<'_, str>> for SharedStr {
    #[inline]
    fn from(s: Cow<'_, str>) -> Self {
        match s {
            Cow::Borrowed(b) => Self::from(b),
            Cow::Owned(o) => Self::from(o),
        }
    }
}

impl PartialEq<str> for SharedStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for SharedStr {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl PartialEq<String> for SharedStr {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        &*self.0 == other.as_str()
    }
}

impl PartialEq<SharedStr> for &str {
    #[inline]
    fn eq(&self, other: &SharedStr) -> bool {
        *self == &*other.0
    }
}

impl PartialEq<SharedStr> for String {
    #[inline]
    fn eq(&self, other: &SharedStr) -> bool {
        self.as_str() == &*other.0
    }
}

impl Serialize for SharedStr {
    #[inline]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SharedStr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = SharedStr;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(SharedStr::from(v))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(SharedStr::from(v))
            }
        }
        deserializer.deserialize_str(Visitor)
    }
}

/// Fast non-cryptographic FNV-1a hasher for small internal string interning tables.
#[derive(Default)]
pub struct FnvHasher(u64);

impl Hasher for FnvHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

pub type FastBuildHasher = BuildHasherDefault<FnvHasher>;

/// File-local string interner that deduplicates accounts, currencies, and flags
/// without global locks or cross-reload retention.
#[derive(Default)]
pub struct Interner {
    set: HashSet<SharedStr, FastBuildHasher>,
}

impl Interner {
    #[inline]
    pub fn intern(&mut self, s: &str) -> SharedStr {
        if let Some(common) = common_static_str(s) {
            return common;
        }
        if let Some(existing) = self.set.get(s) {
            return existing.clone();
        }
        let shared = SharedStr::from(s);
        self.set.insert(shared.clone());
        shared
    }
}

static FLAG_STAR: LazyLock<SharedStr> = LazyLock::new(|| SharedStr(Arc::from("*")));
static FLAG_BANG: LazyLock<SharedStr> = LazyLock::new(|| SharedStr(Arc::from("!")));
static FLAG_PAD: LazyLock<SharedStr> = LazyLock::new(|| SharedStr(Arc::from("P")));
static BOOKING_STRICT: LazyLock<SharedStr> = LazyLock::new(|| SharedStr(Arc::from("STRICT")));

#[inline]
pub fn common_static_str(s: &str) -> Option<SharedStr> {
    match s {
        "" => Some(SharedStr::empty()),
        "*" => Some(FLAG_STAR.clone()),
        "!" => Some(FLAG_BANG.clone()),
        "P" => Some(FLAG_PAD.clone()),
        "STRICT" => Some(BOOKING_STRICT.clone()),
        _ => None,
    }
}

/// Compact metadata map: 8 bytes when empty (zero heap allocation).
#[allow(clippy::box_collection)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata(Option<Box<BTreeMap<SharedStr, Value>>>);

impl Metadata {
    #[inline]
    pub const fn new() -> Self {
        Self(None)
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_none_or(|m| m.is_empty())
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |m| m.len())
    }
    #[inline]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.as_ref()?.get(key)
    }
    #[inline]
    pub fn insert(&mut self, key: SharedStr, value: Value) -> Option<Value> {
        self.0
            .get_or_insert_with(|| Box::new(BTreeMap::new()))
            .insert(key, value)
    }
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = (&SharedStr, &Value)> {
        self.0.as_deref().into_iter().flat_map(|m| m.iter())
    }
}

impl Index<&str> for Metadata {
    type Output = Value;
    fn index(&self, key: &str) -> &Self::Output {
        self.get(key).expect("no entry found for key")
    }
}

impl FromIterator<(SharedStr, Value)> for Metadata {
    fn from_iter<T: IntoIterator<Item = (SharedStr, Value)>>(iter: T) -> Self {
        let mut iter = iter.into_iter().peekable();
        if iter.peek().is_none() {
            return Self(None);
        }
        Self(Some(Box::new(iter.collect())))
    }
}

impl Serialize for Metadata {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Some(map) => map.serialize(serializer),
            None => {
                use serde::ser::SerializeMap;
                serializer.serialize_map(Some(0))?.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Metadata {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = BTreeMap::<SharedStr, Value>::deserialize(deserializer)?;
        if map.is_empty() {
            Ok(Self(None))
        } else {
            Ok(Self(Some(Box::new(map))))
        }
    }
}

/// Compact tag/link set: 8 bytes when empty (zero heap allocation).
#[allow(clippy::box_collection)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagSet(Option<Box<BTreeSet<SharedStr>>>);

impl TagSet {
    #[inline]
    pub const fn new() -> Self {
        Self(None)
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_none_or(|s| s.is_empty())
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |s| s.len())
    }
    #[inline]
    pub fn contains(&self, value: &str) -> bool {
        self.0.as_ref().is_some_and(|s| s.contains(value))
    }
    #[inline]
    pub fn insert(&mut self, value: SharedStr) -> bool {
        self.0
            .get_or_insert_with(|| Box::new(BTreeSet::new()))
            .insert(value)
    }
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = &SharedStr> {
        self.0.as_deref().into_iter().flat_map(|s| s.iter())
    }
}

impl FromIterator<SharedStr> for TagSet {
    fn from_iter<T: IntoIterator<Item = SharedStr>>(iter: T) -> Self {
        let mut iter = iter.into_iter().peekable();
        if iter.peek().is_none() {
            return Self(None);
        }
        Self(Some(Box::new(iter.collect())))
    }
}

impl Serialize for TagSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Some(set) => set.serialize(serializer),
            None => {
                use serde::ser::SerializeSeq;
                serializer.serialize_seq(Some(0))?.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for TagSet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let set = BTreeSet::<SharedStr>::deserialize(deserializer)?;
        if set.is_empty() {
            Ok(Self(None))
        } else {
            Ok(Self(Some(Box::new(set))))
        }
    }
}

/// Entry identifier that avoids allocating a separate String for every entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryId {
    SourceLine { file: SharedStr, line: u32 },
    Document(SharedStr),
    Custom(SharedStr),
}

impl fmt::Display for EntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceLine { file, line } => write!(f, "{file}:{line}"),
            Self::Document(path) => write!(f, "document:{path}"),
            Self::Custom(s) => f.write_str(s),
        }
    }
}

impl Serialize for EntryId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Custom(s) => serializer.serialize_str(s),
            _ => serializer.collect_str(self),
        }
    }
}

impl<'de> Deserialize<'de> for EntryId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::Custom(SharedStr::deserialize(deserializer)?))
    }
}

pub type Balances = BTreeMap<SharedStr, BTreeMap<SharedStr, Decimal>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub file: SharedStr,
    pub line: u32,
    pub column: u32,
}
impl Source {
    #[inline]
    pub fn new(file: impl Into<SharedStr>, line: usize, column: usize) -> Self {
        Self {
            file: file.into(),
            line: line.min(u32::MAX as usize) as u32,
            column: column.min(u32::MAX as usize) as u32,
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
    pub code: SharedStr,
    pub message: String,
    pub source: Source,
}
impl Diagnostic {
    pub fn error(code: &str, message: impl Into<String>, source: &Source) -> Self {
        Self {
            severity: Severity::Error,
            code: SharedStr::from(code),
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
    pub currency: SharedStr,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmountSpec {
    pub number: Option<Decimal>,
    pub currency: Option<SharedStr>,
}
impl AmountSpec {
    #[inline]
    pub fn complete(&self) -> Option<Amount> {
        Some(Amount {
            number: self.number.clone()?,
            currency: self.currency.clone()?,
        })
    }
}
impl From<Amount> for AmountSpec {
    #[inline]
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
    String(SharedStr),
    Account(SharedStr),
    Currency(SharedStr),
    Date(NaiveDate),
    Tag(SharedStr),
    Bool(bool),
    Number(Decimal),
    Amount(Amount),
    Null,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostSpec {
    pub per: Option<Decimal>,
    pub total: Option<Decimal>,
    pub currency: Option<SharedStr>,
    pub date: Option<NaiveDate>,
    pub label: Option<SharedStr>,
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
    pub flag: Option<char>,
    pub account: SharedStr,
    pub units: AmountSpec,
    pub cost: Option<Box<CostSpec>>,
    pub price: Option<Box<PriceSpec>>,
    pub metadata: Metadata,
    pub inferred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Directive {
    Open {
        account: SharedStr,
        currencies: Vec<SharedStr>,
        booking: Option<SharedStr>,
    },
    Close {
        account: SharedStr,
    },
    Commodity {
        currency: SharedStr,
    },
    Transaction {
        flag: SharedStr,
        payee: Option<SharedStr>,
        narration: Box<str>,
        postings: Vec<Posting>,
    },
    Balance {
        account: SharedStr,
        amount: Amount,
        tolerance: Option<Box<Decimal>>,
    },
    Pad {
        account: SharedStr,
        source_account: SharedStr,
    },
    Note {
        account: SharedStr,
        comment: Box<str>,
    },
    Document {
        account: SharedStr,
        path: SharedStr,
    },
    Price {
        currency: SharedStr,
        amount: Amount,
    },
    Event {
        name: Box<str>,
        value: Box<str>,
    },
    Query {
        name: Box<str>,
        query: Box<str>,
    },
    Custom {
        name: Box<str>,
        values: Vec<Value>,
    },
}
impl Directive {
    #[inline]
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
            | Self::Document { account, .. } => vec![account.as_str()],
            Self::Pad {
                account,
                source_account,
            } => vec![account.as_str(), source_account.as_str()],
            _ => vec![],
        }
    }
    #[inline]
    pub fn any_account(&self, mut predicate: impl FnMut(&str) -> bool) -> bool {
        match self {
            Self::Transaction { postings, .. } => postings.iter().any(|p| predicate(&p.account)),
            Self::Open { account, .. }
            | Self::Close { account }
            | Self::Balance { account, .. }
            | Self::Note { account, .. }
            | Self::Document { account, .. } => predicate(account),
            Self::Pad {
                account,
                source_account,
            } => predicate(account) || predicate(source_account),
            _ => false,
        }
    }
    #[inline]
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
    pub id: EntryId,
    pub source: Source,
    pub date: NaiveDate,
    pub metadata: Metadata,
    pub tags: TagSet,
    pub links: TagSet,
    pub generated: bool,
    #[serde(flatten)]
    pub directive: Directive,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Control {
    Option {
        name: SharedStr,
        value: SharedStr,
    },
    Include {
        pattern: SharedStr,
    },
    Plugin {
        module: SharedStr,
        config: Option<SharedStr>,
    },
    PushTag {
        tag: SharedStr,
    },
    PopTag {
        tag: SharedStr,
    },
    PushMeta {
        key: SharedStr,
        value: Value,
    },
    PopMeta {
        key: SharedStr,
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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cost {
    pub number: Decimal,
    pub currency: SharedStr,
    pub date: NaiveDate,
    pub label: Option<SharedStr>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    pub account: SharedStr,
    pub units: Amount,
    pub cost: Option<Box<Cost>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub name: SharedStr,
    pub opened: NaiveDate,
    pub closed: Option<NaiveDate>,
    pub currencies: Vec<SharedStr>,
    pub booking: SharedStr,
    pub metadata: Metadata,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub revision: String,
    pub valid: bool,
    pub files: Vec<SharedStr>,
    pub entries: Vec<Entry>,
    pub configuration: Vec<Configuration>,
    pub diagnostics: Vec<Diagnostic>,
    pub accounts: BTreeMap<SharedStr, Account>,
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
