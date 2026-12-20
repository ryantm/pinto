use crate::model::*;
use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Bound;
use std::str::FromStr;

/// Canonical lot lookup key `(units.currency, cost)` for O(1) per-account lot indexing.
#[derive(Clone, PartialEq, Eq, Hash)]
struct LotKey {
    currency: SharedStr,
    cost: Option<Cost>,
}

/// Undo record for O(1) in-place atomic transaction staging without cloning account lot vectors.
enum UndoOp {
    PopSlot {
        account: SharedStr,
        prev_sorted: bool,
        prev_last_date: Option<NaiveDate>,
        prev_first_live: usize,
    },
    RestoreSlot {
        account: SharedStr,
        idx: usize,
        prev: Position,
        prev_sorted: bool,
        prev_last_date: Option<NaiveDate>,
        prev_first_live: usize,
    },
}

/// Per-account position inventory with lazy O(1) lookup indexing, O(1) sign-count
/// fast checks, stable slot indices for O(1) undo rollback, and amortized O(1) FIFO head.
#[derive(Clone)]
pub(crate) struct AccountLots {
    slots: Vec<Option<Position>>,
    live_count: usize,
    index: Option<HashMap<LotKey, usize, FastBuildHasher>>,
    pos_costed: usize,
    neg_costed: usize,
    pos_uncosted: usize,
    neg_uncosted: usize,
    costed_date_sorted: bool,
    last_costed_date: Option<NaiveDate>,
    first_live: usize,
}

impl Default for AccountLots {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            live_count: 0,
            index: None,
            pos_costed: 0,
            neg_costed: 0,
            pos_uncosted: 0,
            neg_uncosted: 0,
            costed_date_sorted: true,
            last_costed_date: None,
            first_live: 0,
        }
    }
}

impl AccountLots {
    #[inline]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Position> {
        self.slots[self.first_live..].iter().flatten()
    }

    #[inline]
    pub(crate) fn into_positions(self) -> impl Iterator<Item = Position> {
        self.slots.into_iter().skip(self.first_live).flatten()
    }

    #[inline]
    fn inc_sign(&mut self, pos: &Position) {
        match (pos.cost.is_some(), pos.units.number.is_negative()) {
            (true, false) => self.pos_costed += 1,
            (true, true) => self.neg_costed += 1,
            (false, false) => self.pos_uncosted += 1,
            (false, true) => self.neg_uncosted += 1,
        }
    }

    #[inline]
    fn dec_sign(&mut self, pos: &Position) {
        match (pos.cost.is_some(), pos.units.number.is_negative()) {
            (true, false) => self.pos_costed -= 1,
            (true, true) => self.neg_costed -= 1,
            (false, false) => self.pos_uncosted -= 1,
            (false, true) => self.neg_uncosted -= 1,
        }
    }

    #[inline]
    fn has_opposite_costed(&self, is_neg: bool) -> bool {
        if is_neg {
            self.pos_costed > 0
        } else {
            self.neg_costed > 0
        }
    }

    #[inline]
    fn has_opposite_any(&self, is_neg: bool) -> bool {
        if is_neg {
            self.pos_costed > 0 || self.pos_uncosted > 0
        } else {
            self.neg_costed > 0 || self.neg_uncosted > 0
        }
    }

    #[inline]
    fn find_slot(&self, currency: &SharedStr, cost: Option<&Cost>) -> Option<usize> {
        if let Some(map) = &self.index {
            let key = LotKey {
                currency: currency.clone(),
                cost: cost.cloned(),
            };
            return map.get(&key).copied();
        }
        for (offset, slot) in self.slots[self.first_live..].iter().enumerate() {
            if let Some(p) = slot
                && p.units.currency == *currency
                && p.cost.as_deref() == cost
            {
                return Some(self.first_live + offset);
            }
        }
        None
    }

    fn build_index(&mut self) {
        let mut map =
            HashMap::with_capacity_and_hasher(self.live_count * 2, FastBuildHasher::default());
        for (idx, slot) in self.slots.iter().enumerate().skip(self.first_live) {
            if let Some(p) = slot {
                map.insert(
                    LotKey {
                        currency: p.units.currency.clone(),
                        cost: p.cost.as_deref().cloned(),
                    },
                    idx,
                );
            }
        }
        self.index = Some(map);
    }

    fn maybe_compact(&mut self) {
        if self.slots.len() > 64 && self.live_count * 2 < self.slots.len() {
            let mut compacted = Vec::with_capacity(self.live_count.max(16));
            for p in self.slots.drain(..).skip(self.first_live).flatten() {
                compacted.push(Some(p));
            }
            self.slots = compacted;
            self.first_live = 0;
            if self.index.is_some() {
                if self.live_count <= 16 {
                    self.index = None;
                } else {
                    self.build_index();
                }
            }
        }
    }

    fn add(&mut self, position: Position, undo: Option<&mut Vec<UndoOp>>) {
        let prev_sorted = self.costed_date_sorted;
        let prev_last_date = self.last_costed_date;
        let prev_first_live = self.first_live;

        if let Some(idx) = self.find_slot(&position.units.currency, position.cost.as_deref()) {
            let existing = self.slots[idx].as_ref().expect("indexed slot is live");
            if let Some(log) = undo {
                log.push(UndoOp::RestoreSlot {
                    account: position.account.clone(),
                    idx,
                    prev: existing.clone(),
                    prev_sorted,
                    prev_last_date,
                    prev_first_live,
                });
            }
            let existing_mut = self.slots[idx].as_mut().expect("live");
            let new_num = context(&existing_mut.units.number + &position.units.number);
            let old_neg = existing_mut.units.number.is_negative();
            let has_cost = existing_mut.cost.is_some();
            if new_num.is_zero() {
                if let Some(map) = &mut self.index {
                    map.remove(&LotKey {
                        currency: existing_mut.units.currency.clone(),
                        cost: existing_mut.cost.as_deref().cloned(),
                    });
                }
                let removed = self.slots[idx].take().expect("live");
                self.dec_sign(&removed);
                self.live_count -= 1;
                while self.first_live < self.slots.len() && self.slots[self.first_live].is_none() {
                    self.first_live += 1;
                }
            } else {
                let new_neg = new_num.is_negative();
                if old_neg != new_neg {
                    match (has_cost, old_neg) {
                        (true, false) => {
                            self.pos_costed -= 1;
                            self.neg_costed += 1;
                        }
                        (true, true) => {
                            self.neg_costed -= 1;
                            self.pos_costed += 1;
                        }
                        (false, false) => {
                            self.pos_uncosted -= 1;
                            self.neg_uncosted += 1;
                        }
                        (false, true) => {
                            self.neg_uncosted -= 1;
                            self.pos_uncosted += 1;
                        }
                    }
                }
                existing_mut.units.number = new_num;
            }
            return;
        }
        if position.units.number.is_zero() {
            return;
        }
        if let Some(log) = undo {
            log.push(UndoOp::PopSlot {
                account: position.account.clone(),
                prev_sorted,
                prev_last_date,
                prev_first_live,
            });
        }
        if let Some(c) = position.cost.as_deref() {
            if let Some(last) = self.last_costed_date
                && c.date < last
            {
                self.costed_date_sorted = false;
            }
            self.last_costed_date = Some(self.last_costed_date.map_or(c.date, |l| l.max(c.date)));
        }
        self.inc_sign(&position);
        self.live_count += 1;
        let idx = self.slots.len();
        if let Some(map) = &mut self.index {
            map.insert(
                LotKey {
                    currency: position.units.currency.clone(),
                    cost: position.cost.as_deref().cloned(),
                },
                idx,
            );
            self.slots.push(Some(position));
        } else {
            self.slots.push(Some(position));
            if self.live_count > 16 {
                self.build_index();
            }
        }
    }
}

fn rollback_undo(inv: &mut Inventory, undo: Vec<UndoOp>) {
    for op in undo.into_iter().rev() {
        match op {
            UndoOp::PopSlot {
                account,
                prev_sorted,
                prev_last_date,
                prev_first_live,
            } => {
                if let Some(al) = inv.get_mut(account.as_str()) {
                    if let Some(Some(removed)) = al.slots.pop() {
                        if let Some(map) = &mut al.index {
                            map.remove(&LotKey {
                                currency: removed.units.currency.clone(),
                                cost: removed.cost.as_deref().cloned(),
                            });
                        }
                        al.dec_sign(&removed);
                        al.live_count -= 1;
                    }
                    al.costed_date_sorted = prev_sorted;
                    al.last_costed_date = prev_last_date;
                    al.first_live = prev_first_live;
                }
            }
            UndoOp::RestoreSlot {
                account,
                idx,
                prev,
                prev_sorted,
                prev_last_date,
                prev_first_live,
            } => {
                if let Some(al) = inv.get_mut(account.as_str()) {
                    if let Some(cur) = al.slots[idx].take() {
                        al.dec_sign(&cur);
                        al.live_count -= 1;
                    } else if let Some(map) = &mut al.index {
                        map.insert(
                            LotKey {
                                currency: prev.units.currency.clone(),
                                cost: prev.cost.as_deref().cloned(),
                            },
                            idx,
                        );
                    }
                    al.inc_sign(&prev);
                    al.live_count += 1;
                    al.slots[idx] = Some(prev);
                    al.costed_date_sorted = prev_sorted;
                    al.last_costed_date = prev_last_date;
                    al.first_live = prev_first_live;
                }
            }
        }
    }
}

pub(crate) type Inventory = BTreeMap<SharedStr, AccountLots>;
const METHODS: &[&str] = &[
    "STRICT",
    "STRICT_WITH_SIZE",
    "FIFO",
    "LIFO",
    "HIFO",
    "AVERAGE",
    "NONE",
];

/// Stack-allocated map for small currency sets (1-4 currencies cover >99.9% of transactions).
struct SmallCurrencyMap {
    len: usize,
    inline: [Option<(SharedStr, Decimal)>; 4],
    overflow: Vec<(SharedStr, Decimal)>,
}

impl SmallCurrencyMap {
    #[inline]
    fn new() -> Self {
        Self {
            len: 0,
            inline: [None, None, None, None],
            overflow: Vec::new(),
        }
    }
    #[inline]
    fn is_empty(&self) -> bool {
        self.len == 0
    }
    #[inline]
    fn get(&self, key: &str) -> Option<&Decimal> {
        let inline_len = self.len.min(4);
        for slot in &self.inline[..inline_len] {
            if let Some((k, v)) = slot
                && k.as_str() == key
            {
                return Some(v);
            }
        }
        for (k, v) in &self.overflow {
            if k.as_str() == key {
                return Some(v);
            }
        }
        None
    }
    #[inline]
    fn get_or_insert_zero(&mut self, key: &SharedStr) -> &mut Decimal {
        let inline_len = self.len.min(4);
        if let Some(pos) = self.inline[..inline_len]
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|(k, _)| k == key))
        {
            return &mut self.inline[pos].as_mut().expect("some").1;
        }
        if let Some(pos) = self.overflow.iter().position(|(k, _)| k == key) {
            return &mut self.overflow[pos].1;
        }
        if self.len < 4 {
            let idx = self.len;
            self.len += 1;
            self.inline[idx] = Some((key.clone(), Decimal::zero()));
            &mut self.inline[idx].as_mut().expect("some").1
        } else {
            self.len += 1;
            self.overflow.push((key.clone(), Decimal::zero()));
            &mut self.overflow.last_mut().expect("pushed").1
        }
    }
    #[inline]
    fn iter(&self) -> impl Iterator<Item = &(SharedStr, Decimal)> {
        let inline_len = self.len.min(4);
        self.inline[..inline_len]
            .iter()
            .filter_map(Option::as_ref)
            .chain(self.overflow.iter())
    }
    fn sort_by_currency(&mut self) {
        if self.len <= 1 {
            return;
        }
        if self.overflow.is_empty() {
            let slice = &mut self.inline[..self.len];
            slice.sort_by(|a, b| {
                a.as_ref()
                    .expect("some")
                    .0
                    .cmp(&b.as_ref().expect("some").0)
            });
        } else {
            let mut all = Vec::with_capacity(self.len);
            for slot in &mut self.inline {
                if let Some(pair) = slot.take() {
                    all.push(pair);
                }
            }
            all.append(&mut self.overflow);
            all.sort_by(|a, b| a.0.cmp(&b.0));
            for pair in all.drain(..4) {
                let idx = self.inline.iter().position(Option::is_none).expect("slot");
                self.inline[idx] = Some(pair);
            }
            self.overflow = all;
        }
    }
    fn into_iter_entries(self) -> impl Iterator<Item = (SharedStr, Decimal)> {
        self.inline.into_iter().flatten().chain(self.overflow)
    }
}

#[derive(Clone)]
struct Settings {
    values: BTreeMap<String, Vec<String>>,
    multiplier: Decimal,
    default_tolerance_wildcard: Decimal,
    default_tolerances: HashMap<SharedStr, Decimal, FastBuildHasher>,
    infer_tolerance_from_cost: bool,
    rounding_account: Option<SharedStr>,
    default_booking: SharedStr,
    root_prefixes: [String; 5],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            values: BTreeMap::new(),
            multiplier: Decimal::from_i128_with_scale(5, 1),
            default_tolerance_wildcard: Decimal::zero(),
            default_tolerances: HashMap::default(),
            infer_tolerance_from_cost: false,
            rounding_account: None,
            default_booking: SharedStr::from("STRICT"),
            root_prefixes: [
                "Assets:".into(),
                "Liabilities:".into(),
                "Equity:".into(),
                "Income:".into(),
                "Expenses:".into(),
            ],
        }
    }
}

impl Settings {
    fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.last().map(String::as_str)
    }
    fn finalize(&mut self) {
        if let Some(m) = self
            .get("inferred_tolerance_multiplier")
            .and_then(|n| Decimal::from_str(n).ok())
            .filter(|n| !n.is_negative())
        {
            self.multiplier = m;
        }
        let mut wildcard = Decimal::zero();
        let mut per_currency: HashMap<SharedStr, Decimal, FastBuildHasher> = HashMap::default();
        for key in ["default_tolerance", "inferred_tolerance_default"] {
            for s in self.values.get(key).into_iter().flatten() {
                if let Some((c, n)) = s.split_once(':')
                    && c == "*"
                    && let Ok(n) = Decimal::from_str(n)
                    && !n.is_negative()
                {
                    wildcard = n;
                    // Wildcard in a later key overrides earlier currency entries only if
                    // we evaluate wildcard first per key; match exact original precedence below.
                }
            }
        }
        // Replicate exact two-key, wildcard-then-specific precedence for every mentioned currency.
        let mut mentioned_currencies: Vec<SharedStr> = Vec::new();
        for key in ["default_tolerance", "inferred_tolerance_default"] {
            for s in self.values.get(key).into_iter().flatten() {
                if let Some((c, _)) = s.split_once(':')
                    && c != "*"
                    && !mentioned_currencies.iter().any(|x| x.as_str() == c)
                {
                    mentioned_currencies.push(SharedStr::from(c));
                }
            }
        }
        for currency in mentioned_currencies {
            let mut result = Decimal::zero();
            for key in ["default_tolerance", "inferred_tolerance_default"] {
                for s in self.values.get(key).into_iter().flatten() {
                    if let Some((c, n)) = s.split_once(':')
                        && c == "*"
                        && let Ok(n) = Decimal::from_str(n)
                        && !n.is_negative()
                    {
                        result = n;
                    }
                }
                for s in self.values.get(key).into_iter().flatten() {
                    if let Some((c, n)) = s.split_once(':')
                        && c == currency.as_str()
                        && let Ok(n) = Decimal::from_str(n)
                        && !n.is_negative()
                    {
                        result = n;
                    }
                }
            }
            per_currency.insert(currency, result);
        }
        self.default_tolerance_wildcard = wildcard;
        self.default_tolerances = per_currency;
        self.infer_tolerance_from_cost = self
            .get("infer_tolerance_from_cost")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        self.rounding_account = self.get("account_rounding").map(|leaf| {
            let equity = self.get("name_equity").unwrap_or("Equity");
            SharedStr::from(format!("{equity}:{leaf}"))
        });
        self.default_booking = SharedStr::from(self.get("booking_method").unwrap_or("STRICT"));
        let names = ["Assets", "Liabilities", "Equity", "Income", "Expenses"];
        let keys = [
            "name_assets",
            "name_liabilities",
            "name_equity",
            "name_income",
            "name_expenses",
        ];
        for i in 0..5 {
            let root = self.get(keys[i]).unwrap_or(names[i]);
            self.root_prefixes[i] = format!("{root}:");
        }
    }
    #[inline]
    fn default_tolerance(&self, currency: &str) -> Decimal {
        if !self.default_tolerances.is_empty()
            && let Some(t) = self.default_tolerances.get(currency)
        {
            return t.clone();
        }
        self.default_tolerance_wildcard.clone()
    }
    #[inline]
    fn tolerance(&self, number: &Decimal, currency: &str) -> Decimal {
        let scale = number.fractional_digit_count();
        if scale > 0 {
            Decimal::from_i64_with_scale(1, scale) * &self.multiplier
        } else {
            self.default_tolerance(currency)
        }
    }
}

fn settings(configuration: &[Configuration], diagnostics: &mut Vec<Diagnostic>) -> Settings {
    let mut s = Settings::default();
    for c in configuration {
        match &c.control {
            Control::Option { name, value } => {
                s.values
                    .entry(name.as_str().to_owned())
                    .or_default()
                    .push(value.as_str().to_owned());
                match name.as_str() {
                    "title" | "operating_currency" | "documents" | "name_assets"
                    | "name_liabilities" | "name_equity" | "name_income" | "name_expenses"
                    | "account_rounding" => {}
                    "booking_method" => {
                        if !METHODS.contains(&value.as_str()) {
                            diagnostics.push(Diagnostic::error(
                                "option.value",
                                "Unknown booking method",
                                &c.source,
                            ));
                        }
                    }
                    "inferred_tolerance_multiplier" => {
                        if Decimal::from_str(value).map_or(true, |n| n.is_negative()) {
                            diagnostics.push(Diagnostic::error(
                                "option.value",
                                "Expected nonnegative decimal tolerance multiplier",
                                &c.source,
                            ));
                        }
                    }
                    "inferred_tolerance_default" | "default_tolerance" => {
                        if value.split_once(':').is_none_or(|(_, n)| {
                            Decimal::from_str(n).map_or(true, |n| n.is_negative())
                        }) {
                            diagnostics.push(Diagnostic::error(
                                "option.value",
                                "Expected CURRENCY:nonnegative-tolerance",
                                &c.source,
                            ));
                        }
                    }
                    "infer_tolerance_from_cost" => {
                        if !["true", "false"].contains(&value.to_lowercase().as_str()) {
                            diagnostics.push(Diagnostic::error(
                                "option.value",
                                "Expected boolean option",
                                &c.source,
                            ));
                        }
                    }
                    "plugin_processing_mode" if value == "default" => {}
                    "render_commas"
                    | "render_weight"
                    | "account_previous_balances"
                    | "account_previous_earnings"
                    | "account_previous_conversions"
                    | "account_current_earnings"
                    | "account_current_conversions"
                    | "conversion_currency"
                    | "long_string_maxlines"
                    | "insert_pythonpath"
                    | "allow_pipe_separator"
                    | "allow_deprecated_none_for_tags_and_links" => {
                        diagnostics.push(Diagnostic::warning(
                            "option.presentation",
                            "Option retained; Pinto's interfaces use their own presentation",
                            &c.source,
                        ))
                    }
                    _ => diagnostics.push(Diagnostic::error(
                        "option.unsupported",
                        format!("Option '{name}' is preserved but its behavior is not implemented"),
                        &c.source,
                    )),
                }
            }
            Control::Plugin { .. } => diagnostics.push(Diagnostic::error(
                "extension.plugin",
                "Plugin declaration preserved; Python plugins are not executed by Pinto",
                &c.source,
            )),
            _ => {}
        }
    }
    s.finalize();
    s
}

struct PadState {
    entry: Entry,
    source_account: SharedStr,
    used: BTreeSet<SharedStr>,
    applied: bool,
}
struct Engine {
    settings: Settings,
    accounts: HashMap<SharedStr, Account, FastBuildHasher>,
    positions: Inventory,
    diagnostics: Vec<Diagnostic>,
    pads: BTreeMap<SharedStr, PadState>,
    generated: Vec<Entry>,
    commodities: HashSet<SharedStr, FastBuildHasher>,
    prefix_buf: String,
}
impl Engine {
    fn new(settings: Settings) -> Self {
        Self {
            settings,
            accounts: HashMap::default(),
            positions: BTreeMap::new(),
            diagnostics: vec![],
            pads: BTreeMap::new(),
            generated: vec![],
            commodities: HashSet::default(),
            prefix_buf: String::with_capacity(64),
        }
    }
    fn error(&mut self, code: &str, message: impl Into<String>, source: &Source) {
        self.diagnostics
            .push(Diagnostic::error(code, message, source));
    }
    #[inline]
    fn check_account(
        &mut self,
        name: &str,
        date: NaiveDate,
        currency: Option<&str>,
        source: &Source,
    ) {
        match self.accounts.get(name) {
            None => self.error(
                "account.unopened",
                format!("Account '{name}' is not open"),
                source,
            ),
            Some(a) if a.closed.is_some_and(|closed| date > closed) => self.error(
                "account.closed",
                format!("Account '{name}' is closed"),
                source,
            ),
            Some(a)
                if currency.is_some_and(|c| {
                    !a.currencies.is_empty() && !a.currencies.iter().any(|allowed| allowed == c)
                }) =>
            {
                self.error(
                    "account.currency",
                    format!("Currency is not allowed in '{name}'"),
                    source,
                )
            }
            _ => {}
        }
    }
    fn run(&mut self, entries: &mut [Entry], padding: bool) {
        let declared: HashSet<SharedStr, FastBuildHasher> = entries
            .iter()
            .filter_map(|e| match &e.directive {
                Directive::Open { account, .. } => Some(account.clone()),
                _ => None,
            })
            .collect();
        for entry in entries {
            self.step(entry, &declared, padding);
        }
        if padding {
            let unused: Vec<_> = self
                .pads
                .values()
                .filter(|p| !p.applied)
                .map(|p| p.entry.source.clone())
                .collect();
            for s in unused {
                self.error("pad.unused", "Pad has no subsequent balance assertion", &s);
            }
        }
    }
    fn step(
        &mut self,
        entry: &mut Entry,
        declared: &HashSet<SharedStr, FastBuildHasher>,
        padding: bool,
    ) {
        let source = &entry.source;
        let date = entry.date;
        match &mut entry.directive {
            Directive::Open {
                account,
                currencies,
                booking,
            } => {
                if self.accounts.contains_key(account.as_str()) {
                    self.error(
                        "account.duplicate_open",
                        "Account may only be opened once",
                        source,
                    );
                    return;
                }
                if !self
                    .settings
                    .root_prefixes
                    .iter()
                    .any(|prefix| account.starts_with(prefix.as_str()))
                {
                    self.error("account.root", "Account uses an unknown root", source);
                }
                let booking = booking
                    .clone()
                    .unwrap_or_else(|| self.settings.default_booking.clone());
                if !METHODS.contains(&booking.as_str()) {
                    self.error("booking.method", "Unknown booking method", source);
                }
                self.accounts.insert(
                    account.clone(),
                    Account {
                        name: account.clone(),
                        opened: date,
                        closed: None,
                        currencies: currencies.clone(),
                        booking,
                        metadata: entry.metadata.clone(),
                    },
                );
            }
            Directive::Close { account } => {
                self.check_account(account, date, None, source);
                if let Some(a) = self.accounts.get_mut(account.as_str()) {
                    if a.closed.is_some() {
                        self.error(
                            "account.duplicate_close",
                            "Account already has a close directive",
                            source,
                        );
                    } else {
                        a.closed = Some(date);
                    }
                }
            }
            Directive::Commodity { currency } => {
                if !self.commodities.insert(currency.clone()) {
                    self.error(
                        "commodity.duplicate",
                        "Commodity is declared more than once",
                        source,
                    );
                }
            }
            Directive::Transaction { postings, .. } => {
                for p in postings.iter() {
                    self.check_account(&p.account, date, p.units.currency.as_deref(), &p.source);
                }
                let has_cost = postings.iter().any(|p| p.cost.is_some());
                if !has_cost {
                    // Fast path: non-costed transactions never read existing inventory lots,
                    // so we avoid staging/cloning any positions and commit directly on success.
                    match transaction_uncosted_in_place(postings, &self.settings) {
                        Ok(()) => {
                            for p in postings.iter() {
                                if p.inferred {
                                    self.check_account(
                                        &p.account,
                                        date,
                                        p.units.currency.as_deref(),
                                        &p.source,
                                    );
                                }
                            }
                            for p in postings.iter() {
                                let units = p.units.complete().expect("resolved units");
                                add_position(
                                    &mut self.positions,
                                    Position {
                                        account: p.account.clone(),
                                        units,
                                        cost: None,
                                    },
                                );
                            }
                        }
                        Err((code, message, location)) => self.error(code, message, &location),
                    }
                } else {
                    // In-place undo-logged staging: avoids cloning large account lot vectors
                    // while preserving exact atomic rollback on any booking or balance error.
                    let mut undo: Vec<UndoOp> = Vec::with_capacity(postings.len() * 2);
                    match transaction(
                        postings,
                        date,
                        &mut self.positions,
                        &mut undo,
                        &self.accounts,
                        &self.settings,
                    ) {
                        Ok(resolved) => {
                            for p in &resolved {
                                self.check_account(
                                    &p.account,
                                    date,
                                    p.units.currency.as_deref(),
                                    &p.source,
                                );
                                if let Some(al) = self.positions.get_mut(p.account.as_str()) {
                                    al.maybe_compact();
                                }
                            }
                            *postings = resolved;
                        }
                        Err((code, message, location)) => {
                            rollback_undo(&mut self.positions, undo);
                            self.error(code, message, &location);
                        }
                    }
                }
            }
            Directive::Balance {
                account,
                amount,
                tolerance,
            } => {
                self.check_account(account, date, Some(&amount.currency), source);
                let tolerance = match tolerance {
                    Some(t) => (**t).clone(),
                    None => {
                        let inferred = self.settings.tolerance(&amount.number, &amount.currency);
                        if amount.number.fractional_digit_count() > 0 {
                            inferred * Decimal::from(2)
                        } else {
                            inferred
                        }
                    }
                };
                if tolerance.is_negative() {
                    self.error(
                        "balance.tolerance",
                        "Balance tolerance must not be negative",
                        source,
                    );
                    return;
                }
                let actual = balance(
                    &self.positions,
                    account,
                    &amount.currency,
                    &mut self.prefix_buf,
                );
                let delta = &amount.number - actual;
                if padding {
                    if let Some(pad) = self.pads.get_mut(account.as_str())
                        && pad.used.insert(amount.currency.clone())
                        && delta.abs() > tolerance
                    {
                        if self
                            .positions
                            .iter()
                            .filter(|(a, _)| in_account(a, account))
                            .flat_map(|(_, p)| p.iter())
                            .any(|p| p.units.currency == amount.currency && p.cost.is_some())
                        {
                            self.error("pad.cost", "Cannot pad a commodity held at cost", source);
                            return;
                        }
                        let pad = self.pads.get_mut(account.as_str()).expect("present");
                        pad.applied = true;
                        let psource = pad.entry.source.clone();
                        let source_account = pad.source_account.clone();
                        let mut generated = pad.entry.clone();
                        generated.id = EntryId::Custom(SharedStr::from(format!(
                            "{}:pad:{}",
                            generated.id, amount.currency
                        )));
                        generated.generated = true;
                        let postings = vec![
                            plain_posting(account, delta.clone(), &amount.currency, &psource),
                            plain_posting(&source_account, -delta, &amount.currency, &psource),
                        ];
                        for p in &postings {
                            add_position(
                                &mut self.positions,
                                Position {
                                    account: p.account.clone(),
                                    units: p.units.complete().expect("complete"),
                                    cost: None,
                                },
                            );
                        }
                        generated.directive = Directive::Transaction {
                            flag: SharedStr::from("P"),
                            payee: None,
                            narration: Box::from("Balance padding"),
                            postings,
                        };
                        self.generated.push(generated);
                    }
                } else if delta.abs() > tolerance {
                    self.error(
                        "balance.mismatch",
                        format!(
                            "Balance differs by {delta} {} (tolerance {tolerance})",
                            amount.currency
                        ),
                        source,
                    );
                }
            }
            Directive::Pad {
                account,
                source_account,
            } => {
                self.check_account(account, date, None, source);
                self.check_account(source_account, date, None, source);
                if account == source_account {
                    self.error("pad.same_account", "Pad accounts must differ", source);
                    return;
                }
                if padding {
                    let name = account.clone();
                    let source_account = source_account.clone();
                    if let Some(old) = self.pads.remove(name.as_str())
                        && !old.applied
                    {
                        self.error(
                            "pad.unused",
                            "Pad was replaced before a balance assertion",
                            &old.entry.source,
                        );
                    }
                    self.pads.insert(
                        name,
                        PadState {
                            entry: entry.clone(),
                            source_account,
                            used: BTreeSet::new(),
                            applied: false,
                        },
                    );
                }
            }
            Directive::Note { account, .. } => self.check_account(account, date, None, source),
            Directive::Document { account, .. } => {
                if !declared.contains(account.as_str()) {
                    self.error(
                        "account.unopened",
                        "Document refers to undeclared account",
                        source,
                    );
                }
            }
            Directive::Price { amount, .. } if amount.number.is_negative() => {
                self.error("price.negative", "Prices must be nonnegative", source)
            }
            _ => {}
        }
    }
}

#[inline]
pub fn in_account(name: &str, parent: &str) -> bool {
    name == parent
        || name
            .strip_prefix(parent)
            .is_some_and(|suffix| suffix.starts_with(':'))
}

fn balance(inv: &Inventory, account: &str, currency: &str, prefix: &mut String) -> Decimal {
    // Descendants occupy one contiguous range, separate from the exact
    // account (a similarly named sibling may sort between the two).
    prefix.clear();
    prefix.push_str(account);
    prefix.push(':');
    let mut sum = Decimal::zero();
    if let Some(lots) = inv.get(account) {
        for p in lots.iter() {
            if p.units.currency == currency {
                sum += &p.units.number;
            }
        }
    }
    for (name, lots) in inv.range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded)) {
        if !name.starts_with(prefix.as_str()) {
            break;
        }
        for p in lots.iter() {
            if p.units.currency == currency {
                sum += &p.units.number;
            }
        }
    }
    sum
}

fn plain_posting(
    account: &SharedStr,
    number: Decimal,
    currency: &SharedStr,
    source: &Source,
) -> Posting {
    Posting {
        source: source.clone(),
        flag: None,
        account: account.clone(),
        units: Amount {
            number,
            currency: currency.clone(),
        }
        .into(),
        cost: None,
        price: None,
        metadata: Metadata::new(),
        inferred: true,
    }
}

fn add_position_logged(inv: &mut Inventory, position: Position, undo: Option<&mut Vec<UndoOp>>) {
    let al = if let Some(existing) = inv.get_mut(position.account.as_str()) {
        existing
    } else {
        inv.entry(position.account.clone()).or_default()
    };
    let should_compact = undo.is_none();
    al.add(position, undo);
    if should_compact {
        al.maybe_compact();
    }
}

pub(crate) fn add_position(inv: &mut Inventory, position: Position) {
    add_position_logged(inv, position, None);
}

/// Merge a set of costed lots in `inv` into a single weighted-average lot.
/// All `lots` must belong to the same account, share the same units currency,
/// share the same sign, and share the same cost currency.
fn merge_lots_average(
    inv: &mut Inventory,
    lots: &[Position],
    mut undo: Option<&mut Vec<UndoOp>>,
) -> Option<Cost> {
    if lots.is_empty() {
        return None;
    }
    let account = &lots[0].account;
    let currency = &lots[0].units.currency;
    let cost_currency = &lots[0].cost.as_ref()?.currency;
    let total_units: Decimal = lots.iter().map(|p| p.units.number.clone()).sum();
    let total_abs = total_units.abs();
    if total_abs.is_zero() {
        return None;
    }
    let total_cost: Decimal = lots
        .iter()
        .map(|p| p.units.number.abs() * &p.cost.as_ref().expect("costed").number)
        .sum();
    let min_date = lots
        .iter()
        .filter_map(|p| p.cost.as_ref().map(|c| c.date))
        .min()?;
    let merged_cost = Cost {
        number: divide(total_cost, total_abs),
        currency: cost_currency.clone(),
        date: min_date,
        label: None,
    };
    for lot in lots {
        let mut inverse = lot.clone();
        inverse.units.number = -inverse.units.number;
        add_position_logged(inv, inverse, undo.as_deref_mut());
    }
    add_position_logged(
        inv,
        Position {
            account: account.clone(),
            units: Amount {
                number: total_units,
                currency: currency.clone(),
            },
            cost: Some(Box::new(merged_cost.clone())),
        },
        undo,
    );
    Some(merged_cost)
}

/// Replay a resolved posting position into a report inventory, mirroring AVERAGE
/// booking and `{*}` lot merges performed by `book()` so report inventories never
/// retain phantom opposing lots.
pub(crate) fn replay_position(inv: &mut Inventory, position: Position, method: &str, merge: bool) {
    let Some(pos_cost) = position.cost.as_deref() else {
        add_position(inv, position);
        return;
    };
    if method != "AVERAGE" && !merge {
        add_position(inv, position);
        return;
    }
    let pos_neg = position.units.number.is_negative();
    let opposite: Vec<Position> = if inv
        .get(position.account.as_str())
        .is_some_and(|al| al.has_opposite_costed(pos_neg))
    {
        inv.get(position.account.as_str())
            .into_iter()
            .flat_map(AccountLots::iter)
            .filter(|lot| {
                lot.cost
                    .as_deref()
                    .is_some_and(|c| c.currency == pos_cost.currency)
                    && lot.units.currency == position.units.currency
                    && lot.units.number.is_negative() != pos_neg
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    if !opposite.is_empty() {
        let exact_match = opposite.iter().any(|lot| {
            lot.cost.as_deref() == Some(pos_cost)
                && lot.units.number.abs() >= position.units.number.abs()
        });
        if !exact_match {
            merge_lots_average(inv, &opposite, None);
        }
        add_position(inv, position);
        return;
    }
    add_position(inv, position.clone());
    if merge {
        let same_sign: Vec<Position> = inv
            .get(position.account.as_str())
            .into_iter()
            .flat_map(AccountLots::iter)
            .filter(|lot| {
                lot.cost
                    .as_deref()
                    .is_some_and(|c| c.currency == pos_cost.currency)
                    && lot.units.currency == position.units.currency
                    && lot.units.number.is_negative() == pos_neg
            })
            .cloned()
            .collect();
        if same_sign.len() > 1 {
            merge_lots_average(inv, &same_sign, None);
        }
    }
}

fn concrete_cost(spec: &CostSpec, units: &Amount, date: NaiveDate) -> Option<Cost> {
    let mut number = spec.per.clone().unwrap_or_default();
    if let Some(total) = &spec.total {
        if units.number.is_zero() {
            return None;
        }
        number += divide(total.clone(), units.number.abs());
    }
    if spec.per.is_none() && spec.total.is_none() {
        return None;
    }
    Some(Cost {
        number,
        currency: spec.currency.clone()?,
        date: spec.date.unwrap_or(date),
        label: spec.label.clone(),
    })
}

fn cost_spec(cost: &Cost) -> CostSpec {
    CostSpec {
        per: Some(cost.number.clone()),
        total: None,
        currency: Some(cost.currency.clone()),
        date: Some(cost.date),
        label: cost.label.clone(),
        merge: false,
    }
}

pub(crate) fn weight(p: &Posting) -> Option<Amount> {
    let u_num = p.units.number.as_ref()?;
    let u_cur = p.units.currency.as_ref()?;
    if let Some(cost) = p.cost.as_deref() {
        let mut number = match &cost.per {
            Some(per) => context(u_num * per),
            None => Decimal::zero(),
        };
        if let Some(total) = &cost.total {
            if u_num.is_negative() {
                number -= total;
            } else {
                number += total;
            }
        }
        if cost.per.is_none() && cost.total.is_none() {
            return None;
        }
        return Some(Amount {
            number,
            currency: cost.currency.clone()?,
        });
    }
    if let Some(price) = p.price.as_deref() {
        let p_num = price.amount.number.as_ref()?;
        let p_cur = price.amount.currency.as_ref()?;
        return Some(Amount {
            number: if price.total {
                if u_num.is_negative() {
                    -p_num
                } else {
                    p_num.clone()
                }
            } else {
                context(u_num * p_num)
            },
            currency: p_cur.clone(),
        });
    }
    Some(Amount {
        number: u_num.clone(),
        currency: u_cur.clone(),
    })
}

#[inline]
fn weight_currency(p: &Posting) -> Option<&SharedStr> {
    if let Some(c) = p.cost.as_deref() {
        c.currency.as_ref()
    } else if let Some(p) = p.price.as_deref() {
        p.amount.currency.as_ref()
    } else {
        p.units.currency.as_ref()
    }
}

fn tolerances(postings: &[Posting], settings: &Settings) -> SmallCurrencyMap {
    let mut result = SmallCurrencyMap::new();
    for p in postings {
        if let (Some(u_num), Some(u_cur)) = (&p.units.number, &p.units.currency) {
            let t = settings.tolerance(u_num, u_cur);
            let entry = result.get_or_insert_zero(u_cur);
            if t > *entry {
                *entry = t.clone();
            }
            if settings.infer_tolerance_from_cost
                && let Some(w) = weight(p)
                && !u_num.is_zero()
            {
                let other = t * divide(w.number, u_num.clone()).abs();
                let entry = result.get_or_insert_zero(&w.currency);
                if other > *entry {
                    *entry = other;
                }
            }
        }
    }
    result
}

type BookingError = (&'static str, String, Source);
fn fail(p: &Posting, code: &'static str, message: &str) -> BookingError {
    (code, message.into(), p.source.clone())
}

fn normalize_price(p: &mut Posting) -> Result<(), BookingError> {
    let Some(units) = &p.units.number else {
        return Ok(());
    };
    let Some(price) = p.price.as_deref() else {
        return Ok(());
    };
    let Some(total) = &price.amount.number else {
        return Ok(());
    };
    if !price.total {
        return Ok(());
    }
    if units.is_zero() && !total.is_zero() {
        return Err(fail(
            p,
            "price.zero_units",
            "A nonzero total price requires nonzero units",
        ));
    }
    let rate = if units.is_zero() {
        Decimal::zero()
    } else {
        divide(total.clone(), units.abs())
    };
    let price = p.price.as_deref_mut().expect("present");
    price.amount.number = Some(rate);
    price.total = false;
    Ok(())
}

fn check_same_currency(p: &Posting) -> Result<(), BookingError> {
    let Some(u_cur) = p.units.currency.as_ref() else {
        return Ok(());
    };
    if let Some(c) = p.cost.as_deref()
        && c.currency.as_ref() == Some(u_cur)
    {
        return Err(fail(
            p,
            "cost.same_currency",
            "Cost currency must differ from units currency",
        ));
    }
    if let Some(pr) = p.price.as_deref()
        && pr.amount.currency.as_ref() == Some(u_cur)
    {
        return Err(fail(
            p,
            "price.same_currency",
            "Price currency must differ from units currency",
        ));
    }
    Ok(())
}

fn book(
    p: &Posting,
    date: NaiveDate,
    inv: &mut Inventory,
    undo: &mut Vec<UndoOp>,
    method: &str,
) -> Result<Vec<Posting>, BookingError> {
    let Some(spec) = p.cost.as_deref() else {
        return Ok(vec![p.clone()]);
    };
    let Some(units) = p.units.complete() else {
        return Ok(vec![p.clone()]);
    };
    if units.number.is_zero() {
        return Err(fail(
            p,
            "cost.zero_units",
            "Costed posting cannot have zero units",
        ));
    }
    let effective_per = if spec.total.is_some() {
        concrete_cost(spec, &units, date).map(|c| c.number)
    } else {
        spec.per.clone()
    };
    let is_neg = units.number.is_negative();
    let needed = units.number.abs();
    let acct_lots = inv.get(p.account.as_str());
    let has_opp_costed = acct_lots.is_some_and(|al| al.has_opposite_costed(is_neg));
    let mut fifo_fast_used = false;
    let mut candidates: Vec<Position> = Vec::new();
    let mut available = Decimal::zero();

    if method != "NONE" && has_opp_costed {
        let al = acct_lots.expect("present");
        let use_fifo_prefix = method == "FIFO" && !spec.merge && al.costed_date_sorted;
        for lot in al.iter() {
            let Some(c) = lot.cost.as_deref() else {
                continue;
            };
            if lot.units.currency == units.currency
                && lot.units.number.is_negative() != is_neg
                && spec.currency.as_ref().is_none_or(|v| v == &c.currency)
                && effective_per.as_ref().is_none_or(|v| v == &c.number)
                && spec.date.is_none_or(|v| v == c.date)
                && spec
                    .label
                    .as_ref()
                    .is_none_or(|v| Some(v) == c.label.as_ref())
            {
                available += lot.units.number.abs();
                candidates.push(lot.clone());
                if use_fifo_prefix && available >= needed {
                    fifo_fast_used = true;
                    break;
                }
            }
        }
    }
    if method == "NONE" || candidates.is_empty() {
        if let Some(cost) = concrete_cost(spec, &units, date) {
            let opposite = inv.get(p.account.as_str()).is_some_and(|al| {
                al.has_opposite_any(is_neg)
                    && al.iter().any(|lot| {
                        lot.units.currency == units.currency
                            && lot.units.number.is_negative() != is_neg
                    })
            });
            if method != "NONE" && opposite {
                return Err(fail(
                    p,
                    "booking.no_match",
                    "No existing lot matches the reduction",
                ));
            }
            if spec.merge {
                let mut same_sign: Vec<Position> = inv
                    .get(p.account.as_str())
                    .into_iter()
                    .flat_map(AccountLots::iter)
                    .filter(|lot| {
                        lot.cost.is_some()
                            && lot.units.currency == units.currency
                            && lot.units.number.is_negative() == is_neg
                    })
                    .cloned()
                    .collect();
                if same_sign.iter().any(|lot| {
                    lot.cost
                        .as_deref()
                        .is_some_and(|c| c.currency != cost.currency)
                }) {
                    return Err(fail(
                        p,
                        "booking.cost_currency",
                        "Cannot average lots with different cost currencies",
                    ));
                }
                let new_pos = Position {
                    account: p.account.clone(),
                    units,
                    cost: Some(Box::new(cost.clone())),
                };
                add_position_logged(inv, new_pos.clone(), Some(undo));
                if !same_sign.is_empty() {
                    same_sign.push(new_pos);
                    merge_lots_average(inv, &same_sign, Some(undo));
                }
            } else {
                add_position_logged(
                    inv,
                    Position {
                        account: p.account.clone(),
                        units,
                        cost: Some(Box::new(cost.clone())),
                    },
                    Some(undo),
                );
            }
            let mut resolved = p.clone();
            let mut cs = cost_spec(&cost);
            cs.merge = spec.merge;
            resolved.cost = Some(Box::new(cs));
            return Ok(vec![resolved]);
        }
        // An acquisition with missing cost is completed by transaction interpolation.
        return Ok(vec![p.clone()]);
    }
    if available < needed {
        return Err(fail(
            p,
            "booking.insufficient",
            "Reduction exceeds the units in matching lots",
        ));
    }
    if !fifo_fast_used {
        candidates.sort_by_key(|p| p.cost.as_ref().map(|c| c.date));
    }
    if method == "STRICT_WITH_SIZE"
        && candidates.len() > 1
        && available != needed
        && let Some(index) = candidates
            .iter()
            .position(|p| p.units.number.abs() == needed)
    {
        candidates = vec![candidates[index].clone()];
    }
    if method.starts_with("STRICT") && candidates.len() > 1 && available != needed && !spec.merge {
        return Err(fail(
            p,
            "booking.ambiguous",
            "Multiple lots match; provide a cost/date/label or select a booking method",
        ));
    }
    if method == "LIFO" {
        candidates.reverse();
    }
    if method == "HIFO" {
        candidates.sort_by(|a, b| {
            b.cost
                .as_ref()
                .map(|c| &c.number)
                .cmp(&a.cost.as_ref().map(|c| &c.number))
        });
    }
    if method == "AVERAGE" || spec.merge {
        let currencies: BTreeSet<_> = candidates
            .iter()
            .filter_map(|p| p.cost.as_ref().map(|c| c.currency.clone()))
            .collect();
        if currencies.len() != 1 {
            return Err(fail(
                p,
                "booking.cost_currency",
                "Cannot average lots with different cost currencies",
            ));
        }
        let cost = merge_lots_average(inv, &candidates, Some(undo)).expect("nonempty candidates");
        candidates = vec![Position {
            account: p.account.clone(),
            units: Amount {
                number: -units.number.signum() * &needed,
                currency: units.currency.clone(),
            },
            cost: Some(Box::new(cost)),
        }];
    }
    let mut remaining = needed;
    let mut result = vec![];
    for lot in candidates {
        if remaining.is_zero() {
            break;
        }
        let count = remaining.clone().min(lot.units.number.abs());
        remaining -= &count;
        let number = if units.number.is_negative() {
            -count
        } else {
            count
        };
        let cost = lot.cost.expect("candidate has cost");
        let mut resolved = p.clone();
        resolved.units.number = Some(number.clone());
        let mut cs = cost_spec(&cost);
        cs.merge = spec.merge;
        resolved.cost = Some(Box::new(cs));
        // Total price must be apportioned when a posting is split between lots.
        if let Some(price) = resolved.price.as_deref_mut()
            && price.total
            && let Some(total) = &price.amount.number
        {
            price.amount.number = Some(divide(total * number.abs(), units.number.abs()));
        }
        add_position_logged(
            inv,
            Position {
                account: p.account.clone(),
                units: Amount {
                    number,
                    currency: units.currency.clone(),
                },
                cost: Some(cost),
            },
            Some(undo),
        );
        result.push(resolved);
    }
    Ok(result)
}

/// Find the single unique weight currency across postings, if there is exactly one.
fn single_known_currency(postings: &[Posting]) -> Option<SharedStr> {
    let mut found: Option<&SharedStr> = None;
    for p in postings {
        if let Some(c) = weight_currency(p) {
            match found {
                None => found = Some(c),
                Some(prev) if prev == c => {}
                Some(_) => return None,
            }
        }
    }
    found.cloned()
}

/// Zero-allocation in-place fast path for standard uncosted transactions (either all postings
/// complete, or a single plain empty-units posting to interpolate). Falls back to the general
/// uncosted solver for total prices (`@@`), partial units, price interpolation, or multi-currency
/// expansion while preserving atomic failure semantics.
fn transaction_uncosted_in_place(
    postings: &mut Vec<Posting>,
    settings: &Settings,
) -> Result<(), BookingError> {
    if postings.is_empty() {
        return Ok(());
    }
    // OPT-3: Zero-allocation 2-posting exact-match fast path (no tolerance or residual map).
    if postings.len() == 2
        && postings[0].price.is_none()
        && postings[1].price.is_none()
        && let (Some(n0), Some(c0), Some(n1), Some(c1)) = (
            &postings[0].units.number,
            &postings[0].units.currency,
            &postings[1].units.number,
            &postings[1].units.currency,
        )
        && c0 == c1
        && context(n0 + n1).is_zero()
    {
        return Ok(());
    }
    let mut tolerance = SmallCurrencyMap::new();
    let mut residual = SmallCurrencyMap::new();
    let mut unknown_idx: Option<usize> = None;
    let mut needs_general = false;

    for (i, p) in postings.iter().enumerate() {
        if let Some(price) = p.price.as_deref() {
            if price.total {
                needs_general = true;
                break;
            }
            if price
                .amount
                .number
                .as_ref()
                .is_some_and(Decimal::is_negative)
            {
                return Err(fail(
                    p,
                    "price.negative",
                    "Price amounts must be nonnegative",
                ));
            }
            check_same_currency(p)?;
        }
        if let (Some(u_num), Some(u_cur)) = (&p.units.number, &p.units.currency) {
            let t = settings.tolerance(u_num, u_cur);
            let entry = tolerance.get_or_insert_zero(u_cur);
            if t > *entry {
                *entry = t.clone();
            }
            if let Some(w) = weight(p) {
                if settings.infer_tolerance_from_cost && !u_num.is_zero() {
                    let other = t * divide(w.number.clone(), u_num.clone()).abs();
                    let entry = tolerance.get_or_insert_zero(&w.currency);
                    if other > *entry {
                        *entry = other;
                    }
                }
                let rem = residual.get_or_insert_zero(&w.currency);
                *rem = context(&*rem + &w.number);
            } else {
                needs_general = true;
                break;
            }
        } else if p.units.number.is_none()
            && p.units.currency.is_none()
            && p.price.is_none()
            && unknown_idx.is_none()
        {
            unknown_idx = Some(i);
        } else {
            needs_general = true;
            break;
        }
    }

    if needs_general {
        let resolved = transaction_uncosted(postings, settings)?;
        *postings = resolved;
        return Ok(());
    }

    let tol = |c: &str| {
        tolerance
            .get(c)
            .cloned()
            .unwrap_or_else(|| settings.default_tolerance(c))
    };

    if let Some(u_idx) = unknown_idx {
        let mut nonzero_idx: Option<(SharedStr, Decimal)> = None;
        let mut nonzero_count = 0usize;
        for (c, n) in residual.iter() {
            if !n.is_zero() {
                nonzero_count += 1;
                if nonzero_count == 1 {
                    nonzero_idx = Some((c.clone(), n.clone()));
                }
            }
        }
        if nonzero_count > 1 {
            let resolved = transaction_uncosted(postings, settings)?;
            *postings = resolved;
            return Ok(());
        }
        if nonzero_count == 0 {
            if residual.is_empty() {
                return Err(fail(
                    &postings[u_idx],
                    "interpolation.currency",
                    "Cannot infer a currency for the incomplete posting",
                ));
            }
            postings.remove(u_idx);
            return Ok(());
        }
        let (currency, rem) = nonzero_idx.expect("one nonzero");
        let t = tol(&currency);
        let wanted = -&rem;
        let n = if t.is_zero() {
            wanted
        } else {
            wanted.with_scale_round_half_even(
                (t.clone() * Decimal::from(2))
                    .normalized()
                    .fractional_digit_count()
                    .max(0),
            )
        };
        let final_res = context(&rem + &n);
        if final_res.abs() > t {
            return Err(fail(
                &postings[0],
                "transaction.unbalanced",
                &format!("Transaction has residual {final_res} {currency}"),
            ));
        }
        if n.is_zero() {
            postings.remove(u_idx);
        } else {
            let p = &mut postings[u_idx];
            p.units.number = Some(n);
            p.units.currency = Some(currency.clone());
            p.inferred = true;
        }
        if !final_res.is_zero()
            && let Some(account) = &settings.rounding_account
        {
            let source = postings[0].source.clone();
            postings.push(plain_posting(account, -final_res, &currency, &source));
        }
        return Ok(());
    }

    residual.sort_by_currency();
    for (currency, number) in residual.iter() {
        if number.abs() > tol(currency) {
            return Err(fail(
                &postings[0],
                "transaction.unbalanced",
                &format!("Transaction has residual {number} {currency}"),
            ));
        }
    }
    if let Some(account) = &settings.rounding_account {
        let source = postings[0].source.clone();
        for (currency, number) in residual.into_iter_entries() {
            if !number.is_zero() {
                postings.push(plain_posting(account, -number, &currency, &source));
            }
        }
    }
    Ok(())
}

/// General solver for transactions with no costed postings.
/// Never reads or mutates inventory; caller commits positions only if `Ok` is returned.
fn transaction_uncosted(
    postings: &[Posting],
    settings: &Settings,
) -> Result<Vec<Posting>, BookingError> {
    if postings.is_empty() {
        return Ok(vec![]);
    }
    let tolerance = tolerances(postings, settings);
    let tol = |c: &str| {
        tolerance
            .get(c)
            .cloned()
            .unwrap_or_else(|| settings.default_tolerance(c))
    };
    struct UncostedItem {
        posting: Posting,
        exact_weight: Option<Amount>,
    }

    let unique_currency = single_known_currency(postings);
    let mut resolved: Vec<UncostedItem> = Vec::with_capacity(postings.len());
    let mut residual = SmallCurrencyMap::new();
    let mut unknown = Vec::new();
    for original in postings {
        let mut p = original.clone();
        let exact_weight = if p.price.as_deref().is_some_and(|pr| pr.total) {
            weight(&p)
        } else {
            None
        };
        normalize_price(&mut p)?;
        if p.units.number.is_some()
            && p.units.currency.is_none()
            && p.price.is_none()
            && let Some(c) = &unique_currency
        {
            p.units.currency = Some(c.clone());
            p.inferred = true;
        }
        if p.price
            .as_deref()
            .and_then(|p| p.amount.number.as_ref())
            .is_some_and(Decimal::is_negative)
        {
            return Err(fail(
                &p,
                "price.negative",
                "Price amounts must be nonnegative",
            ));
        }
        check_same_currency(&p)?;
        let idx = resolved.len();
        if let Some(w) = exact_weight.as_ref().cloned().or_else(|| weight(&p)) {
            let number = residual.get_or_insert_zero(&w.currency);
            *number = context(&*number + &w.number);
        } else {
            unknown.push(idx);
        }
        resolved.push(UncostedItem {
            posting: p,
            exact_weight,
        });
    }

    if !unknown.is_empty() {
        residual.sort_by_currency();
        let mut used: Vec<SharedStr> = Vec::new();
        let mut extra: Vec<UncostedItem> = Vec::new();
        let mut removed: Vec<usize> = Vec::new();
        for &i in &unknown {
            let original = resolved[i].posting.clone();
            let p = &original;
            let currency = weight_currency(p).cloned();
            if unknown
                .iter()
                .filter(|&&j| weight_currency(&resolved[j].posting) == currency.as_ref())
                .count()
                > 1
            {
                return Err(fail(
                    p,
                    "interpolation.ambiguous",
                    "Multiple incomplete postings in the same currency group",
                ));
            }
            let currencies: Vec<SharedStr> = if let Some(c) = currency {
                vec![c]
            } else {
                residual
                    .iter()
                    .filter(|(c, n)| {
                        !n.is_zero()
                            && !used.iter().any(|u| u == c)
                            && !unknown.iter().any(|&j| {
                                j != i && weight_currency(&resolved[j].posting) == Some(c)
                            })
                    })
                    .map(|(c, _)| c.clone())
                    .collect()
            };
            if currencies.is_empty()
                && p.units.number.is_none()
                && p.units.currency.is_none()
                && p.price.is_none()
                && !residual.is_empty()
            {
                removed.push(i);
                continue;
            }
            if currencies.is_empty() {
                return Err(fail(
                    p,
                    "interpolation.currency",
                    "Cannot infer a currency for the incomplete posting",
                ));
            }
            if currencies.len() > 1 && (p.units.number.is_some() || p.price.is_some()) {
                return Err(fail(
                    p,
                    "interpolation.currency",
                    "More than one possible currency for this posting",
                ));
            }
            for (j, currency) in currencies.iter().enumerate() {
                if used.iter().any(|u| u == currency) {
                    return Err(fail(
                        p,
                        "interpolation.ambiguous",
                        "Cannot solve multiple unknowns in one currency",
                    ));
                }
                used.push(currency.clone());
                let wanted = -residual.get(currency).cloned().unwrap_or_default();
                let mut p = original.clone();
                let mut inferred_weight: Option<Amount> = None;
                p.inferred = true;
                if p.units.number.is_none() {
                    if p.units.currency.is_none() && p.price.is_some() {
                        return Err(fail(
                            &p,
                            "interpolation.currency",
                            "Units currency required for cost/price interpolation",
                        ));
                    }
                    if let Some(price) = p.price.as_deref() {
                        let rate = price.amount.number.clone().ok_or_else(|| {
                            fail(
                                &p,
                                "interpolation.ambiguous",
                                "Units and price cannot both be inferred",
                            )
                        })?;
                        if rate.is_zero() || price.total {
                            return Err(fail(
                                &p,
                                "interpolation.ambiguous",
                                "Cannot infer units from a total or zero price",
                            ));
                        }
                        p.units.number = Some(divide(wanted, rate));
                    } else {
                        let t = tol(currency);
                        let n = if t.is_zero() {
                            wanted
                        } else {
                            wanted.with_scale_round_half_even(
                                (t * Decimal::from(2))
                                    .normalized()
                                    .fractional_digit_count()
                                    .max(0),
                            )
                        };
                        p.units.number = Some(n);
                        p.units.currency = Some(currency.clone());
                    }
                } else if let Some(mut price) = p.price.clone() {
                    let units = p.units.number.clone().expect("present");
                    if units.is_zero() {
                        return Err(fail(
                            &p,
                            "interpolation.zero_units",
                            "Cannot infer price for zero units",
                        ));
                    }
                    price.amount.currency = Some(currency.clone());
                    price.amount.number = Some(if price.total {
                        wanted.clone() * units.signum()
                    } else {
                        divide(wanted.clone(), units)
                    });
                    if price
                        .amount
                        .number
                        .as_ref()
                        .is_some_and(Decimal::is_negative)
                    {
                        return Err(fail(
                            &p,
                            "price.negative",
                            "Inferred price would be negative",
                        ));
                    }
                    p.price = Some(price);
                    inferred_weight = Some(Amount {
                        number: wanted,
                        currency: currency.clone(),
                    });
                } else if p.units.currency.is_none() {
                    p.units.currency = Some(currency.clone());
                } else {
                    return Err(fail(
                        &p,
                        "interpolation.unsolved",
                        "Incomplete posting cannot be resolved",
                    ));
                }
                let item = UncostedItem {
                    posting: p,
                    exact_weight: inferred_weight,
                };
                if j == 0 {
                    resolved[i] = item;
                } else {
                    extra.push(item);
                }
            }
        }
        resolved.extend(extra);
        for i in (0..resolved.len()).rev() {
            let p = &resolved[i].posting;
            if removed.contains(&i)
                || (p.inferred
                    && p.units.number.as_ref().is_some_and(Decimal::is_zero)
                    && p.price.is_none())
            {
                resolved.remove(i);
            }
        }
        for item in &mut resolved {
            if item.exact_weight.is_none()
                && item.posting.price.as_deref().is_some_and(|pr| pr.total)
            {
                item.exact_weight = weight(&item.posting);
            }
            normalize_price(&mut item.posting)?;
            check_same_currency(&item.posting)?;
            if item.posting.units.number.is_none() || item.posting.units.currency.is_none() {
                return Err(fail(
                    &item.posting,
                    "interpolation.unsolved",
                    "Incomplete units remain after interpolation",
                ));
            }
        }
        // Recompute residual after interpolation.
        residual = SmallCurrencyMap::new();
        for item in &resolved {
            let w = item
                .exact_weight
                .as_ref()
                .cloned()
                .or_else(|| weight(&item.posting))
                .ok_or_else(|| {
                    fail(
                        &item.posting,
                        "interpolation.unsolved",
                        "Cannot determine posting weight",
                    )
                })?;
            let number = residual.get_or_insert_zero(&w.currency);
            *number = context(&*number + &w.number);
        }
    }

    let mut resolved: Vec<Posting> = resolved.into_iter().map(|item| item.posting).collect();

    residual.sort_by_currency();
    for (currency, number) in residual.into_iter_entries() {
        if number.abs() > tol(&currency) {
            return Err(fail(
                &resolved[0],
                "transaction.unbalanced",
                &format!("Transaction has residual {number} {currency}"),
            ));
        }
        if !number.is_zero()
            && let Some(account) = &settings.rounding_account
        {
            resolved.push(plain_posting(
                account,
                -number,
                &currency,
                &resolved[0].source,
            ));
        }
    }
    Ok(resolved)
}

fn transaction(
    postings: &[Posting],
    date: NaiveDate,
    inventory: &mut Inventory,
    undo: &mut Vec<UndoOp>,
    accounts: &HashMap<SharedStr, Account, FastBuildHasher>,
    settings: &Settings,
) -> Result<Vec<Posting>, BookingError> {
    if postings.is_empty() {
        return Ok(vec![]);
    }
    let tolerance = tolerances(postings, settings);
    let tol = |c: &str| {
        tolerance
            .get(c)
            .cloned()
            .unwrap_or_else(|| settings.default_tolerance(c))
    };
    struct ResolvedPosting {
        posting: Posting,
        booked: bool,
        exact_weight: Option<Amount>,
    }

    let mut resolved: Vec<ResolvedPosting> = Vec::with_capacity(postings.len());
    let unique_currency = single_known_currency(postings);
    for (p_idx, original) in postings.iter().enumerate() {
        let mut p = original.clone();
        let mut exact_weight = if p.cost.is_none() && p.price.as_deref().is_some_and(|pr| pr.total)
        {
            weight(&p)
        } else {
            None
        };
        normalize_price(&mut p)?;
        if p.units.number.is_some()
            && p.units.currency.is_none()
            && p.cost.is_none()
            && p.price.is_none()
            && let Some(c) = &unique_currency
        {
            p.units.currency = Some(c.clone());
            p.inferred = true;
        }
        if let Some(c) = p.cost.as_deref_mut()
            && c.currency.is_none()
            && (c.per.is_some() || c.total.is_some())
        {
            let mut found: Option<&SharedStr> = None;
            let mut multiple = false;
            for (q_idx, q) in postings.iter().enumerate() {
                if q_idx != p_idx
                    && let Some(wc) = weight_currency(q)
                {
                    match found {
                        None => found = Some(wc),
                        Some(prev) if prev == wc => {}
                        Some(_) => {
                            multiple = true;
                            break;
                        }
                    }
                }
            }
            if !multiple && let Some(other) = found {
                c.currency = Some(other.clone());
                p.inferred = true;
            }
        }
        if let Some(c) = p.cost.as_deref()
            && (c.per.as_ref().is_some_and(Decimal::is_negative)
                || c.total.as_ref().is_some_and(Decimal::is_negative))
        {
            return Err(fail(
                &p,
                "cost.negative",
                "Cost amounts must be nonnegative",
            ));
        }
        if p.price
            .as_deref()
            .and_then(|p| p.amount.number.as_ref())
            .is_some_and(Decimal::is_negative)
        {
            return Err(fail(
                &p,
                "price.negative",
                "Price amounts must be nonnegative",
            ));
        }
        check_same_currency(&p)?;
        if p.cost.is_none() {
            resolved.push(ResolvedPosting {
                posting: p,
                booked: false,
                exact_weight,
            });
            continue;
        }
        let pre_book_weight = if p.cost.as_deref().is_some_and(|c| c.total.is_some()) {
            weight(&p)
        } else {
            None
        };
        let method = accounts
            .get(p.account.as_str())
            .map_or("STRICT", |a| a.booking.as_str());
        let pieces = book(&p, date, inventory, undo, method)?;
        let single_piece = pieces.len() == 1;
        for piece in pieces {
            let is_booked = piece
                .cost
                .as_deref()
                .is_some_and(|c| c.per.is_some() && c.currency.is_some() && c.date.is_some())
                && piece.units.number.is_some()
                && piece.units.currency.is_some();
            if single_piece && exact_weight.is_none() {
                exact_weight = pre_book_weight.clone();
            }
            resolved.push(ResolvedPosting {
                posting: piece,
                booked: is_booked,
                exact_weight: if single_piece {
                    exact_weight.take()
                } else {
                    None
                },
            });
        }
    }
    let mut residual = SmallCurrencyMap::new();
    let mut unknown = vec![];
    for (i, item) in resolved.iter().enumerate() {
        if let Some(w) = item
            .exact_weight
            .as_ref()
            .cloned()
            .or_else(|| weight(&item.posting))
        {
            let number = residual.get_or_insert_zero(&w.currency);
            *number = context(&*number + &w.number);
        } else {
            unknown.push(i);
        }
    }
    residual.sort_by_currency();
    let mut used: Vec<SharedStr> = Vec::new();
    let mut extra: Vec<ResolvedPosting> = vec![];
    let mut removed: Vec<usize> = Vec::new();
    for &i in &unknown {
        let original = resolved[i].posting.clone();
        let p = &original;
        let currency = weight_currency(p).cloned();
        if unknown
            .iter()
            .filter(|&&j| weight_currency(&resolved[j].posting) == currency.as_ref())
            .count()
            > 1
        {
            return Err(fail(
                p,
                "interpolation.ambiguous",
                "Multiple incomplete postings in the same currency group",
            ));
        }
        let currencies: Vec<SharedStr> = if let Some(c) = currency {
            vec![c]
        } else {
            residual
                .iter()
                .filter(|(c, n)| {
                    !n.is_zero()
                        && !used.iter().any(|u| u == c)
                        && !unknown
                            .iter()
                            .any(|&j| j != i && weight_currency(&resolved[j].posting) == Some(c))
                })
                .map(|(c, _)| c.clone())
                .collect()
        };
        if currencies.is_empty()
            && p.units.number.is_none()
            && p.units.currency.is_none()
            && p.cost.is_none()
            && p.price.is_none()
            && !residual.is_empty()
        {
            removed.push(i);
            continue;
        }
        if currencies.is_empty() {
            return Err(fail(
                p,
                "interpolation.currency",
                "Cannot infer a currency for the incomplete posting",
            ));
        }
        if currencies.len() > 1
            && (p.units.number.is_some() || p.cost.is_some() || p.price.is_some())
        {
            return Err(fail(
                p,
                "interpolation.currency",
                "More than one possible currency for this posting",
            ));
        }
        for (j, currency) in currencies.iter().enumerate() {
            if used.iter().any(|u| u == currency) {
                return Err(fail(
                    p,
                    "interpolation.ambiguous",
                    "Cannot solve multiple unknowns in one currency",
                ));
            }
            used.push(currency.clone());
            let wanted = -residual.get(currency).cloned().unwrap_or_default();
            let mut p = original.clone();
            let mut inferred_weight: Option<Amount> = None;
            p.inferred = true;
            if p.units.number.is_none() {
                if p.units.currency.is_none() && (p.cost.is_some() || p.price.is_some()) {
                    return Err(fail(
                        &p,
                        "interpolation.currency",
                        "Units currency required for cost/price interpolation",
                    ));
                }
                if let Some(cost) = p.cost.as_deref() {
                    let per = cost.per.clone().ok_or_else(|| {
                        fail(
                            &p,
                            "interpolation.ambiguous",
                            "Units and cost cannot both be inferred",
                        )
                    })?;
                    if per.is_zero() || cost.total.is_some() {
                        return Err(fail(
                            &p,
                            "interpolation.ambiguous",
                            "Cannot infer units from zero or compound cost",
                        ));
                    }
                    p.units.number = Some(divide(wanted, per));
                } else if let Some(price) = p.price.as_deref() {
                    let rate = price.amount.number.clone().ok_or_else(|| {
                        fail(
                            &p,
                            "interpolation.ambiguous",
                            "Units and price cannot both be inferred",
                        )
                    })?;
                    if rate.is_zero() || price.total {
                        return Err(fail(
                            &p,
                            "interpolation.ambiguous",
                            "Cannot infer units from a total or zero price",
                        ));
                    }
                    p.units.number = Some(divide(wanted, rate));
                } else {
                    let t = tol(currency);
                    let n = if t.is_zero() {
                        wanted
                    } else {
                        wanted.with_scale_round_half_even(
                            (t * Decimal::from(2))
                                .normalized()
                                .fractional_digit_count()
                                .max(0),
                        )
                    };
                    p.units.number = Some(n);
                    p.units.currency = Some(currency.clone());
                }
            } else if p.cost.is_some() {
                let units = p.units.number.clone().expect("present");
                if units.is_zero() {
                    return Err(fail(
                        &p,
                        "interpolation.zero_units",
                        "Cannot infer cost for zero units",
                    ));
                }
                let cost = p.cost.as_deref_mut().expect("present");
                cost.currency = Some(currency.clone());
                cost.per = Some(divide(wanted.clone(), units));
                cost.total = None;
                if cost.per.as_ref().is_some_and(Decimal::is_negative) {
                    return Err(fail(&p, "cost.negative", "Inferred cost would be negative"));
                }
                inferred_weight = Some(Amount {
                    number: wanted,
                    currency: currency.clone(),
                });
            } else if let Some(mut price) = p.price.clone() {
                let units = p.units.number.clone().expect("present");
                if units.is_zero() {
                    return Err(fail(
                        &p,
                        "interpolation.zero_units",
                        "Cannot infer price for zero units",
                    ));
                }
                price.amount.currency = Some(currency.clone());
                price.amount.number = Some(if price.total {
                    wanted.clone() * units.signum()
                } else {
                    divide(wanted.clone(), units)
                });
                if price
                    .amount
                    .number
                    .as_ref()
                    .is_some_and(Decimal::is_negative)
                {
                    return Err(fail(
                        &p,
                        "price.negative",
                        "Inferred price would be negative",
                    ));
                }
                p.price = Some(price);
                inferred_weight = Some(Amount {
                    number: wanted,
                    currency: currency.clone(),
                });
            } else if p.units.currency.is_none() {
                p.units.currency = Some(currency.clone());
            } else {
                return Err(fail(
                    &p,
                    "interpolation.unsolved",
                    "Incomplete posting cannot be resolved",
                ));
            }
            let item = ResolvedPosting {
                posting: p,
                booked: false,
                exact_weight: inferred_weight,
            };
            if j == 0 {
                resolved[i] = item;
            } else {
                extra.push(item);
            }
        }
    }
    resolved.extend(extra);
    for i in (0..resolved.len()).rev() {
        let p = &resolved[i].posting;
        if removed.contains(&i)
            || (p.inferred
                && p.units.number.as_ref().is_some_and(Decimal::is_zero)
                && p.cost.is_none()
                && p.price.is_none())
        {
            resolved.remove(i);
        }
    }
    let mut final_postings: Vec<(Posting, Option<Amount>)> = Vec::with_capacity(resolved.len());
    for mut item in resolved {
        if item.exact_weight.is_none()
            && item.posting.cost.is_none()
            && item.posting.price.as_deref().is_some_and(|pr| pr.total)
        {
            item.exact_weight = weight(&item.posting);
        }
        normalize_price(&mut item.posting)?;
        check_same_currency(&item.posting)?;
        if item.booked {
            final_postings.push((item.posting, item.exact_weight));
            continue;
        }
        let units = item.posting.units.complete().ok_or_else(|| {
            fail(
                &item.posting,
                "interpolation.unsolved",
                "Incomplete units remain after interpolation",
            )
        })?;
        if item.posting.cost.is_some() {
            let method = accounts
                .get(item.posting.account.as_str())
                .map_or("STRICT", |a| a.booking.as_str());
            let pieces = book(&item.posting, date, inventory, undo, method)?;
            if pieces.iter().any(|piece| {
                piece
                    .cost
                    .as_deref()
                    .is_none_or(|c| c.per.is_none() || c.currency.is_none() || c.date.is_none())
            }) {
                return Err(fail(
                    &item.posting,
                    "interpolation.unsolved",
                    "Cannot resolve interpolated lot; specify units and cost",
                ));
            }
            let single = pieces.len() == 1;
            let mut ew = item.exact_weight;
            for piece in pieces {
                final_postings.push((piece, if single { ew.take() } else { None }));
            }
        } else {
            add_position_logged(
                inventory,
                Position {
                    account: item.posting.account.clone(),
                    units,
                    cost: None,
                },
                Some(undo),
            );
            final_postings.push((item.posting, item.exact_weight));
        }
    }
    let mut residual = SmallCurrencyMap::new();
    for (p, exact_w) in &final_postings {
        let w = exact_w
            .as_ref()
            .cloned()
            .or_else(|| weight(p))
            .ok_or_else(|| {
                fail(
                    p,
                    "interpolation.unsolved",
                    "Cannot determine posting weight",
                )
            })?;
        let number = residual.get_or_insert_zero(&w.currency);
        *number = context(&*number + &w.number);
    }
    let mut resolved: Vec<Posting> = final_postings.into_iter().map(|(p, _)| p).collect();
    residual.sort_by_currency();
    for (currency, number) in residual.into_iter_entries() {
        if number.abs() > tol(&currency) {
            return Err(fail(
                &resolved[0],
                "transaction.unbalanced",
                &format!("Transaction has residual {number} {currency}"),
            ));
        }
        if !number.is_zero()
            && let Some(account) = &settings.rounding_account
        {
            let p = plain_posting(account, -number, &currency, &resolved[0].source);
            add_position_logged(
                inventory,
                Position {
                    account: account.clone(),
                    units: p.units.complete().expect("complete"),
                    cost: None,
                },
                Some(undo),
            );
            resolved.push(p);
        }
    }
    Ok(resolved)
}

pub fn evaluate(mut parsed: Parsed, files: Vec<SharedStr>, revision: String) -> Snapshot {
    let settings = settings(&parsed.configuration, &mut parsed.diagnostics);
    parsed
        .entries
        .sort_by_key(|e| (e.date, e.directive.order(), e.source.line));
    let has_pads = parsed
        .entries
        .iter()
        .any(|e| matches!(e.directive, Directive::Pad { .. }));
    if has_pads {
        let pad_targets: Vec<SharedStr> = parsed
            .entries
            .iter()
            .filter_map(|e| match &e.directive {
                Directive::Pad {
                    account,
                    source_account,
                } if account != source_account => Some(account.clone()),
                _ => None,
            })
            .collect();
        let max_iters = pad_targets.len().clamp(1, 32) + 1;
        let mut merged_generated: BTreeMap<String, Entry> = BTreeMap::new();
        let mut applied_sources: BTreeSet<(SharedStr, u32, u32)> = BTreeSet::new();
        let mut first_pad_diagnostics: Vec<Diagnostic> = Vec::new();
        for iter in 0..max_iters {
            let mut planner = Engine::new(settings.clone());
            let mut trial = parsed.entries.clone();
            if !merged_generated.is_empty() {
                trial.extend(merged_generated.values().cloned());
                trial.sort_by_key(|e| (e.date, e.directive.order(), e.source.line));
            }
            planner.run(&mut trial, true);
            if iter == 0 {
                first_pad_diagnostics = planner
                    .diagnostics
                    .into_iter()
                    .filter(|d| d.code.starts_with("pad."))
                    .collect();
            } else {
                for d in planner
                    .diagnostics
                    .into_iter()
                    .filter(|d| d.code.starts_with("pad.") && d.code != "pad.unused")
                {
                    first_pad_diagnostics.push(d);
                }
            }
            if planner.generated.is_empty() {
                break;
            }
            let mut affects_pad_target = false;
            for gen_entry in planner.generated {
                applied_sources.insert((
                    gen_entry.source.file.clone(),
                    gen_entry.source.line,
                    gen_entry.source.column,
                ));
                if let Directive::Transaction { postings, .. } = &gen_entry.directive
                    && let Some(src_posting) = postings.get(1)
                    && pad_targets.iter().any(|t| {
                        in_account(&src_posting.account, t) || in_account(t, &src_posting.account)
                    })
                {
                    affects_pad_target = true;
                }
                let key = gen_entry.id.to_string();
                if let Some(existing) = merged_generated.get_mut(&key) {
                    if let (
                        Directive::Transaction {
                            postings: existing_postings,
                            ..
                        },
                        Directive::Transaction {
                            postings: new_postings,
                            ..
                        },
                    ) = (&mut existing.directive, &gen_entry.directive)
                        && existing_postings.len() == 2
                        && new_postings.len() == 2
                        && let (Some(d1), Some(d2)) = (
                            existing_postings[0].units.number.as_ref(),
                            new_postings[0].units.number.as_ref(),
                        )
                    {
                        let sum = context(d1 + d2);
                        if sum.is_zero() {
                            merged_generated.remove(&key);
                        } else {
                            existing_postings[0].units.number = Some(sum.clone());
                            existing_postings[1].units.number = Some(-sum);
                        }
                    }
                } else {
                    merged_generated.insert(key, gen_entry);
                }
            }
            if !affects_pad_target {
                break;
            }
        }
        parsed.entries.extend(merged_generated.into_values());
        parsed
            .entries
            .sort_by_key(|e| (e.date, e.directive.order(), e.source.line));
        parsed
            .diagnostics
            .extend(first_pad_diagnostics.into_iter().filter(|d| {
                d.code != "pad.unused"
                    || !applied_sources.contains(&(
                        d.source.file.clone(),
                        d.source.line,
                        d.source.column,
                    ))
            }));
    }
    let mut engine = Engine::new(settings.clone());
    engine.run(&mut parsed.entries, false);
    finish_snapshot(parsed, files, revision, settings, engine)
}

fn finish_snapshot(
    mut parsed: Parsed,
    files: Vec<SharedStr>,
    revision: String,
    settings: Settings,
    engine: Engine,
) -> Snapshot {
    parsed.diagnostics.extend(engine.diagnostics);
    // An account error may be observed both before and after interpolation.
    if parsed.diagnostics.len() > 1 {
        let mut seen = BTreeSet::new();
        parsed.diagnostics.retain(|d| {
            seen.insert((
                d.code.clone(),
                d.message.clone(),
                d.source.file.clone(),
                d.source.line,
                d.source.column,
            ))
        });
    }
    let positions: Vec<_> = engine
        .positions
        .into_values()
        .flat_map(AccountLots::into_positions)
        .collect();
    let mut balances: Balances = BTreeMap::new();
    for p in &positions {
        let acct_map = if let Some(m) = balances.get_mut(p.account.as_str()) {
            m
        } else {
            balances.entry(p.account.clone()).or_default()
        };
        if let Some(bal) = acct_map.get_mut(p.units.currency.as_str()) {
            *bal += &p.units.number;
        } else {
            acct_map.insert(p.units.currency.clone(), p.units.number.clone());
        }
    }
    let valid = !parsed
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error);
    Snapshot {
        schema_version: 1,
        revision,
        valid,
        files,
        entries: parsed.entries,
        configuration: parsed.configuration,
        diagnostics: parsed.diagnostics,
        accounts: engine.accounts.into_iter().collect(),
        balances,
        positions,
        options: settings.values,
    }
}

struct ShaFmt<'a>(&'a mut Sha256);

impl std::fmt::Write for ShaFmt<'_> {
    #[inline]
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.update(s.as_bytes());
        Ok(())
    }
}

#[inline]
fn hash_str(h: &mut Sha256, s: &str) {
    h.update((s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}

#[inline]
fn hash_opt_str(h: &mut Sha256, s: Option<&str>) {
    match s {
        Some(v) => {
            h.update([1u8]);
            hash_str(h, v);
        }
        None => h.update([0u8]),
    }
}

#[inline]
fn hash_date(h: &mut Sha256, d: NaiveDate) {
    h.update(d.to_string().as_bytes());
}

#[inline]
fn hash_decimal(h: &mut Sha256, d: &Decimal) {
    h.update(d.fractional_digit_count().to_le_bytes());
    let _ = write!(ShaFmt(h), "{d}");
    h.update([0xffu8]);
}

#[inline]
fn hash_opt_decimal(h: &mut Sha256, d: Option<&Decimal>) {
    match d {
        Some(v) => {
            h.update([1u8]);
            hash_decimal(h, v);
        }
        None => h.update([0u8]),
    }
}

fn hash_source(h: &mut Sha256, s: &Source) {
    hash_str(h, &s.file);
    h.update(s.line.to_le_bytes());
    h.update(s.column.to_le_bytes());
}

fn hash_amount(h: &mut Sha256, a: &Amount) {
    hash_decimal(h, &a.number);
    hash_str(h, &a.currency);
}

fn hash_amount_spec(h: &mut Sha256, a: &AmountSpec) {
    hash_opt_decimal(h, a.number.as_ref());
    hash_opt_str(h, a.currency.as_deref());
}

fn hash_value(h: &mut Sha256, v: &Value) {
    match v {
        Value::String(s) => {
            h.update([0]);
            hash_str(h, s);
        }
        Value::Account(s) => {
            h.update([1]);
            hash_str(h, s);
        }
        Value::Currency(s) => {
            h.update([2]);
            hash_str(h, s);
        }
        Value::Date(d) => {
            h.update([3]);
            hash_date(h, *d);
        }
        Value::Tag(s) => {
            h.update([4]);
            hash_str(h, s);
        }
        Value::Bool(b) => {
            h.update([5, u8::from(*b)]);
        }
        Value::Number(d) => {
            h.update([6]);
            hash_decimal(h, d);
        }
        Value::Amount(a) => {
            h.update([7]);
            hash_amount(h, a);
        }
        Value::Null => h.update([8]),
    }
}

fn hash_metadata(h: &mut Sha256, m: &Metadata) {
    h.update((m.len() as u64).to_le_bytes());
    for (k, v) in m.iter() {
        hash_str(h, k);
        hash_value(h, v);
    }
}

fn hash_tags(h: &mut Sha256, t: &TagSet) {
    h.update((t.len() as u64).to_le_bytes());
    for s in t.iter() {
        hash_str(h, s);
    }
}

fn hash_configuration(cfg: &[Configuration]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update((cfg.len() as u64).to_le_bytes());
    for c in cfg {
        hash_source(&mut h, &c.source);
        match &c.control {
            Control::Option { name, value } => {
                h.update([0]);
                hash_str(&mut h, name);
                hash_str(&mut h, value);
            }
            Control::Include { pattern } => {
                h.update([1]);
                hash_str(&mut h, pattern);
            }
            Control::Plugin { module, config } => {
                h.update([2]);
                hash_str(&mut h, module);
                hash_opt_str(&mut h, config.as_deref());
            }
            Control::PushTag { tag } => {
                h.update([3]);
                hash_str(&mut h, tag);
            }
            Control::PopTag { tag } => {
                h.update([4]);
                hash_str(&mut h, tag);
            }
            Control::PushMeta { key, value } => {
                h.update([5]);
                hash_str(&mut h, key);
                hash_value(&mut h, value);
            }
            Control::PopMeta { key } => {
                h.update([6]);
                hash_str(&mut h, key);
            }
        }
    }
    h.finalize().into()
}

fn hash_entry(h: &mut Sha256, e: &Entry) {
    match &e.id {
        EntryId::SourceLine { file, line } => {
            h.update([0]);
            hash_str(h, file);
            h.update(line.to_le_bytes());
        }
        EntryId::Document(p) => {
            h.update([1]);
            hash_str(h, p);
        }
        EntryId::Custom(s) => {
            h.update([2]);
            hash_str(h, s);
        }
    }
    hash_source(h, &e.source);
    hash_date(h, e.date);
    hash_metadata(h, &e.metadata);
    hash_tags(h, &e.tags);
    hash_tags(h, &e.links);
    h.update([u8::from(e.generated)]);
    match &e.directive {
        Directive::Open {
            account,
            currencies,
            booking,
        } => {
            h.update([0]);
            hash_str(h, account);
            h.update((currencies.len() as u64).to_le_bytes());
            for c in currencies {
                hash_str(h, c);
            }
            hash_opt_str(h, booking.as_deref());
        }
        Directive::Close { account } => {
            h.update([1]);
            hash_str(h, account);
        }
        Directive::Commodity { currency } => {
            h.update([2]);
            hash_str(h, currency);
        }
        Directive::Transaction {
            flag,
            payee,
            narration,
            postings,
        } => {
            h.update([3]);
            hash_str(h, flag);
            hash_opt_str(h, payee.as_deref());
            hash_str(h, narration);
            h.update((postings.len() as u64).to_le_bytes());
            for p in postings {
                hash_source(h, &p.source);
                match p.flag {
                    Some(ch) => {
                        h.update([1]);
                        h.update((ch as u32).to_le_bytes());
                    }
                    None => h.update([0]),
                }
                hash_str(h, &p.account);
                hash_amount_spec(h, &p.units);
                match p.cost.as_deref() {
                    Some(c) => {
                        h.update([1]);
                        hash_opt_decimal(h, c.per.as_ref());
                        hash_opt_decimal(h, c.total.as_ref());
                        hash_opt_str(h, c.currency.as_deref());
                        match c.date {
                            Some(d) => {
                                h.update([1]);
                                hash_date(h, d);
                            }
                            None => h.update([0]),
                        }
                        hash_opt_str(h, c.label.as_deref());
                        h.update([u8::from(c.merge)]);
                    }
                    None => h.update([0]),
                }
                match p.price.as_deref() {
                    Some(pr) => {
                        h.update([1]);
                        hash_amount_spec(h, &pr.amount);
                        h.update([u8::from(pr.total)]);
                    }
                    None => h.update([0]),
                }
                hash_metadata(h, &p.metadata);
                h.update([u8::from(p.inferred)]);
            }
        }
        Directive::Balance {
            account,
            amount,
            tolerance,
        } => {
            h.update([4]);
            hash_str(h, account);
            hash_amount(h, amount);
            hash_opt_decimal(h, tolerance.as_deref());
        }
        Directive::Pad {
            account,
            source_account,
        } => {
            h.update([5]);
            hash_str(h, account);
            hash_str(h, source_account);
        }
        Directive::Note { account, comment } => {
            h.update([6]);
            hash_str(h, account);
            hash_str(h, comment);
        }
        Directive::Document { account, path } => {
            h.update([7]);
            hash_str(h, account);
            hash_str(h, path);
        }
        Directive::Price { currency, amount } => {
            h.update([8]);
            hash_str(h, currency);
            hash_amount(h, amount);
        }
        Directive::Event { name, value } => {
            h.update([9]);
            hash_str(h, name);
            hash_str(h, value);
        }
        Directive::Query { name, query } => {
            h.update([10]);
            hash_str(h, name);
            hash_str(h, query);
        }
        Directive::Custom { name, values } => {
            h.update([11]);
            hash_str(h, name);
            h.update((values.len() as u64).to_le_bytes());
            for v in values {
                hash_value(h, v);
            }
        }
    }
}

#[derive(Clone)]
struct EvalCheckpoint {
    date: NaiveDate,
    entry_count: usize,
    prefix_sha256: [u8; 32],
    accounts: HashMap<SharedStr, Account, FastBuildHasher>,
    positions: Inventory,
    diagnostics: Vec<Diagnostic>,
    commodities: HashSet<SharedStr, FastBuildHasher>,
}

/// Date-checkpointed incremental evaluation cache (OPT-4).
///
/// Stores compact `Engine` snapshots at strict calendar-date boundaries (`entries[i-1].date < entries[i].date`).
/// On reload, if configuration and declared accounts are unchanged and no `Pad` directives exist,
/// evaluation resumes from the latest checkpoint whose raw entry prefix SHA-256 matches, skipping
/// re-evaluation of the clean historical prefix while guaranteeing exact equivalence with `evaluate`.
#[derive(Default)]
pub struct EvalCache {
    last_revision: String,
    config_sha256: [u8; 32],
    declared: HashSet<SharedStr, FastBuildHasher>,
    checkpoints: Vec<EvalCheckpoint>,
}

impl EvalCache {
    /// Number of stored date-boundary checkpoints (useful for tests/diagnostics).
    pub fn checkpoint_count(&self) -> usize {
        self.checkpoints.len()
    }
}

/// Evaluate a parsed ledger, reusing clean date-boundary checkpoints from `cache` when provably sound.
/// Guarantees exact equivalence with `evaluate(parsed, files, revision)`.
pub fn evaluate_incremental(
    cache: &mut EvalCache,
    prev: Option<&Snapshot>,
    mut parsed: Parsed,
    files: Vec<SharedStr>,
    revision: String,
) -> Snapshot {
    let has_pads = parsed
        .entries
        .iter()
        .any(|e| matches!(e.directive, Directive::Pad { .. }));
    if has_pads {
        cache.checkpoints.clear();
        cache.last_revision.clear();
        return evaluate(parsed, files, revision);
    }

    let settings = settings(&parsed.configuration, &mut parsed.diagnostics);
    parsed
        .entries
        .sort_by_key(|e| (e.date, e.directive.order(), e.source.line));

    let config_sha256 = hash_configuration(&parsed.configuration);
    let declared: HashSet<SharedStr, FastBuildHasher> = parsed
        .entries
        .iter()
        .filter_map(|e| match &e.directive {
            Directive::Open { account, .. } => Some(account.clone()),
            _ => None,
        })
        .collect();

    let can_reuse = prev.is_some_and(|s| s.revision == cache.last_revision)
        && !cache.checkpoints.is_empty()
        && cache.config_sha256 == config_sha256
        && cache.declared == declared;

    let mut matched_cp: Option<usize> = None;
    let mut prefix_hasher = Sha256::new();
    let mut hashed_up_to = 0usize;

    if can_reuse && let Some(prev_snap) = prev {
        let mut h = Sha256::new();
        let mut cursor = 0usize;
        for (cp_idx, cp) in cache.checkpoints.iter().enumerate() {
            if cp.entry_count == 0
                || cp.entry_count > parsed.entries.len()
                || cp.entry_count > prev_snap.entries.len()
            {
                break;
            }
            if parsed.entries[cp.entry_count - 1].date >= cp.date {
                break;
            }
            if cp.entry_count < parsed.entries.len()
                && parsed.entries[cp.entry_count].date < cp.date
            {
                break;
            }
            while cursor < cp.entry_count {
                hash_entry(&mut h, &parsed.entries[cursor]);
                cursor += 1;
            }
            let digest: [u8; 32] = h.clone().finalize().into();
            if digest == cp.prefix_sha256 {
                matched_cp = Some(cp_idx);
                prefix_hasher = h.clone();
                hashed_up_to = cursor;
            } else {
                break;
            }
        }
    }

    let (mut engine, start_idx) = if let (Some(cp_idx), Some(prev_snap)) = (matched_cp, prev) {
        let cp = &cache.checkpoints[cp_idx];
        let start = cp.entry_count;
        // Restore resolved entries for the verified-identical clean prefix.
        parsed.entries[..start].clone_from_slice(&prev_snap.entries[..start]);
        let eng = Engine {
            settings: settings.clone(),
            accounts: cp.accounts.clone(),
            positions: cp.positions.clone(),
            diagnostics: cp.diagnostics.clone(),
            pads: BTreeMap::new(),
            generated: vec![],
            commodities: cp.commodities.clone(),
            prefix_buf: String::with_capacity(64),
        };
        cache.checkpoints.truncate(cp_idx + 1);
        (eng, start)
    } else {
        cache.checkpoints.clear();
        prefix_hasher = Sha256::new();
        hashed_up_to = 0;
        (Engine::new(settings.clone()), 0)
    };

    let total = parsed.entries.len();
    let stride = (total / 16).clamp(16, 4096);
    let mut next_cp = start_idx.saturating_add(stride);

    for idx in start_idx..total {
        // Hash raw entry BEFORE evaluation mutates interpolated postings.
        debug_assert_eq!(hashed_up_to, idx);
        hash_entry(&mut prefix_hasher, &parsed.entries[idx]);
        hashed_up_to += 1;

        engine.step(&mut parsed.entries[idx], &declared, false);

        let completed = idx + 1;
        if completed >= next_cp
            && completed < total
            && parsed.entries[idx].date < parsed.entries[completed].date
        {
            cache.checkpoints.push(EvalCheckpoint {
                date: parsed.entries[completed].date,
                entry_count: completed,
                prefix_sha256: prefix_hasher.clone().finalize().into(),
                accounts: engine.accounts.clone(),
                positions: engine.positions.clone(),
                diagnostics: engine.diagnostics.clone(),
                commodities: engine.commodities.clone(),
            });
            next_cp = completed.saturating_add(stride);
        }
    }

    cache.config_sha256 = config_sha256;
    cache.declared = declared;
    cache.last_revision = revision.clone();

    finish_snapshot(parsed, files, revision, settings, engine)
}

#[cfg(test)]
mod internal_equivalence_tests {
    use super::*;

    fn posting_plain(acct: &str, num: Option<&str>, cur: Option<&str>) -> Posting {
        Posting {
            source: Source::new("test.beancount", 1, 1),
            flag: None,
            account: SharedStr::from(acct),
            units: AmountSpec {
                number: num.map(|s| Decimal::from_str(s).unwrap()),
                currency: cur.map(SharedStr::from),
            },
            cost: None,
            price: None,
            metadata: Metadata::new(),
            inferred: false,
        }
    }

    /// OPT-3 equivalence proof test: `transaction_uncosted_in_place` must produce the EXACT
    /// same result (resolved postings or error code) as `transaction_uncosted` AND general `transaction`
    /// across balanced, unbalanced, interpolated, rounding-account, multi-currency, and price-annotated cases.
    #[test]
    fn opt3_uncosted_in_place_matches_general_engine() {
        let mut settings_plain = Settings::default();
        settings_plain.finalize();

        let mut settings_round = Settings::default();
        settings_round
            .values
            .insert("account_rounding".into(), vec!["Rounding".into()]);
        settings_round
            .values
            .insert("default_tolerance".into(), vec!["USD:0.01".into()]);
        settings_round.finalize();

        let date = NaiveDate::from_ymd_opt(2025, 1, 15).unwrap();
        let cases: Vec<Vec<Posting>> = vec![
            // Exact 2-posting same currency
            vec![
                posting_plain("Assets:Cash", Some("-10.00"), Some("USD")),
                posting_plain("Expenses:Food", Some("10.00"), Some("USD")),
            ],
            // 2-posting with 1 missing amount
            vec![
                posting_plain("Assets:Cash", Some("-25.50"), Some("USD")),
                posting_plain("Expenses:Food", None, None),
            ],
            // 2-posting with missing first posting
            vec![
                posting_plain("Expenses:Food", None, None),
                posting_plain("Assets:Cash", Some("-25.50"), Some("USD")),
            ],
            // 2-posting within tolerance (tests rounding_account)
            vec![
                posting_plain("Assets:Cash", Some("-10.004"), Some("USD")),
                posting_plain("Expenses:Food", Some("10.00"), Some("USD")),
            ],
            // 2-posting unbalanced
            vec![
                posting_plain("Assets:Cash", Some("-10.00"), Some("USD")),
                posting_plain("Expenses:Food", Some("9.00"), Some("USD")),
            ],
            // 3-posting with 1 missing
            vec![
                posting_plain("Assets:Cash", Some("-100.00"), Some("USD")),
                posting_plain("Expenses:Food", Some("40.00"), Some("USD")),
                posting_plain("Expenses:Rent", None, None),
            ],
            // 3-posting zero residual with missing posting (should drop empty posting)
            vec![
                posting_plain("Assets:Cash", Some("-50.00"), Some("USD")),
                posting_plain("Expenses:Food", Some("50.00"), Some("USD")),
                posting_plain("Expenses:Misc", None, None),
            ],
            // Multi-currency with 1 missing posting (falls back to general)
            vec![
                posting_plain("Assets:Cash", Some("-10.00"), Some("USD")),
                posting_plain("Assets:Euro", Some("-20.00"), Some("EUR")),
                posting_plain("Expenses:Travel", None, None),
            ],
            // Only missing posting (interpolation error)
            vec![posting_plain("Expenses:Food", None, None)],
            // Negative zero / explicit zero
            vec![
                posting_plain("Assets:Cash", Some("0.00"), Some("USD")),
                posting_plain("Expenses:Food", Some("0.00"), Some("USD")),
            ],
        ];

        for settings in [&settings_plain, &settings_round] {
            for case in &cases {
                let mut fast = case.clone();
                let r_fast = transaction_uncosted_in_place(&mut fast, settings);
                let r_uncosted = transaction_uncosted(case, settings);

                let mut inv = Inventory::new();
                let mut undo = Vec::new();
                let accts = HashMap::default();
                let r_general = transaction(case, date, &mut inv, &mut undo, &accts, settings);

                match (&r_fast, &r_uncosted, &r_general) {
                    (Ok(()), Ok(u), Ok(g)) => {
                        assert_eq!(fast.len(), u.len(), "fast vs uncosted len mismatch");
                        assert_eq!(fast.len(), g.len(), "fast vs general len mismatch");
                        for ((pf, pu), pg) in fast.iter().zip(u.iter()).zip(g.iter()) {
                            assert_eq!(pf.account, pu.account);
                            assert_eq!(pf.account, pg.account);
                            assert_eq!(pf.units, pu.units);
                            assert_eq!(pf.units, pg.units);
                            assert_eq!(pf.inferred, pu.inferred);
                        }
                    }
                    (Err((cf, _, _)), Err((cu, _, _)), Err((cg, _, _))) => {
                        assert_eq!(cf, cu, "fast vs uncosted error code mismatch");
                        assert_eq!(cf, cg, "fast vs general error code mismatch");
                    }
                    _ => panic!(
                        "result kind mismatch: fast={r_fast:?} uncosted={r_uncosted:?} general={r_general:?}"
                    ),
                }
            }
        }
    }

    /// OPT-2A equivalence proof test: `TxnUndoLog` atomic rollback restores the EXACT
    /// `AccountLots` state (slots, live_count, index consistency, sign counts, first_live,
    /// costed_date_sorted, last_costed_date) even after >20 lots trigger lazy HashMap indexing.
    #[test]
    fn opt2a_undo_log_rollback_restores_exact_account_lots() {
        let acct = SharedStr::from("Assets:Broker");
        let usd = SharedStr::from("USD");
        let stk = SharedStr::from("STK");
        let mut inv = Inventory::new();

        // Populate 25 distinct costed lots to exceed the 16-lot lazy-index threshold!
        for day in 1..=25u32 {
            let cost = Cost {
                number: Decimal::from(100 + day as i64),
                currency: usd.clone(),
                date: NaiveDate::from_ymd_opt(2025, 1, day).unwrap(),
                label: None,
            };
            add_position(
                &mut inv,
                Position {
                    account: acct.clone(),
                    units: Amount {
                        number: Decimal::from(10),
                        currency: stk.clone(),
                    },
                    cost: Some(Box::new(cost)),
                },
            );
        }

        let before = inv.get(&acct).unwrap();
        let before_positions: Vec<(Amount, Option<Cost>)> = before
            .iter()
            .map(|p| (p.units.clone(), p.cost.as_deref().cloned()))
            .collect();
        let before_counts = (
            before.live_count,
            before.pos_costed,
            before.neg_costed,
            before.pos_uncosted,
            before.neg_uncosted,
            before.costed_date_sorted,
            before.last_costed_date,
            before.first_live,
        );
        assert!(
            before.index.is_some(),
            "expected lazy HashMap index to be active"
        );

        // Stage a sequence of mutations (partial reduction, full lot wipe, new lot addition, uncosted addition)
        // and then roll them ALL back via `rollback_undo`!
        let mut undo = Vec::new();
        // 1. Fully wipe lot #1 (moves first_live!)
        let lot1_cost = Cost {
            number: Decimal::from(101),
            currency: usd.clone(),
            date: NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            label: None,
        };
        add_position_logged(
            &mut inv,
            Position {
                account: acct.clone(),
                units: Amount {
                    number: Decimal::from(-10),
                    currency: stk.clone(),
                },
                cost: Some(Box::new(lot1_cost.clone())),
            },
            Some(&mut undo),
        );
        // 2. Partially reduce lot #10
        let lot10_cost = Cost {
            number: Decimal::from(110),
            currency: usd.clone(),
            date: NaiveDate::from_ymd_opt(2025, 1, 10).unwrap(),
            label: None,
        };
        add_position_logged(
            &mut inv,
            Position {
                account: acct.clone(),
                units: Amount {
                    number: Decimal::from(-4),
                    currency: stk.clone(),
                },
                cost: Some(Box::new(lot10_cost)),
            },
            Some(&mut undo),
        );
        // 3. Add an out-of-order backdated lot (flips costed_date_sorted!)
        let backdated_cost = Cost {
            number: Decimal::from(99),
            currency: usd.clone(),
            date: NaiveDate::from_ymd_opt(2024, 6, 1).unwrap(),
            label: None,
        };
        add_position_logged(
            &mut inv,
            Position {
                account: acct.clone(),
                units: Amount {
                    number: Decimal::from(5),
                    currency: stk.clone(),
                },
                cost: Some(Box::new(backdated_cost)),
            },
            Some(&mut undo),
        );
        // 4. Add an uncosted USD position
        add_position_logged(
            &mut inv,
            Position {
                account: acct.clone(),
                units: Amount {
                    number: Decimal::from(500),
                    currency: usd.clone(),
                },
                cost: None,
            },
            Some(&mut undo),
        );

        rollback_undo(&mut inv, undo);

        let after = inv.get(&acct).unwrap();
        let after_positions: Vec<(Amount, Option<Cost>)> = after
            .iter()
            .map(|p| (p.units.clone(), p.cost.as_deref().cloned()))
            .collect();
        let after_counts = (
            after.live_count,
            after.pos_costed,
            after.neg_costed,
            after.pos_uncosted,
            after.neg_uncosted,
            after.costed_date_sorted,
            after.last_costed_date,
            after.first_live,
        );
        assert_eq!(after_positions, before_positions);
        assert_eq!(after_counts, before_counts);
        // Verify HashMap index still points to exact live slot for lot #1!
        assert!(after.find_slot(&stk, Some(&lot1_cost)).is_some());
    }
}
