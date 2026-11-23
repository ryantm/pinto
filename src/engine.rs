use crate::model::*;
use bigdecimal::{RoundingMode, Signed, Zero};
use chrono::NaiveDate;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

type Inventory = BTreeMap<String, Vec<Position>>;
const METHODS: &[&str] = &[
    "STRICT",
    "STRICT_WITH_SIZE",
    "FIFO",
    "LIFO",
    "HIFO",
    "AVERAGE",
    "NONE",
];

#[derive(Clone, Default)]
struct Settings {
    values: BTreeMap<String, Vec<String>>,
}
impl Settings {
    fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.last().map(String::as_str)
    }
    fn rounding_account(&self) -> Option<String> {
        let leaf = self.get("account_rounding")?;
        let equity = self.get("name_equity").unwrap_or("Equity");
        Some(format!("{equity}:{leaf}"))
    }
    fn default_tolerance(&self, currency: &str) -> Decimal {
        let mut result = Decimal::zero();
        for key in ["default_tolerance", "inferred_tolerance_default"] {
            for s in self.values.get(key).into_iter().flatten() {
                if let Some((c, n)) = s.split_once(':')
                    && c == "*"
                    && let Ok(n) = Decimal::from_str(n)
                {
                    result = n;
                }
            }
            for s in self.values.get(key).into_iter().flatten() {
                if let Some((c, n)) = s.split_once(':')
                    && c == currency
                    && let Ok(n) = Decimal::from_str(n)
                {
                    result = n;
                }
            }
        }
        result
    }
    fn multiplier(&self) -> Decimal {
        self.get("inferred_tolerance_multiplier")
            .and_then(|n| Decimal::from_str(n).ok())
            .unwrap_or_else(|| Decimal::new(5.into(), 1))
    }
    fn tolerance(&self, number: &Decimal, currency: &str) -> Decimal {
        let scale = number.fractional_digit_count();
        if scale > 0 {
            Decimal::new(1.into(), scale) * self.multiplier()
        } else {
            self.default_tolerance(currency)
        }
    }
    fn roots(&self) -> Vec<String> {
        ["Assets", "Liabilities", "Equity", "Income", "Expenses"]
            .map(|root| {
                self.get(&format!("name_{}", root.to_lowercase()))
                    .unwrap_or(root)
                    .to_owned()
            })
            .to_vec()
    }
}

fn settings(configuration: &[Configuration], diagnostics: &mut Vec<Diagnostic>) -> Settings {
    let mut s = Settings::default();
    for c in configuration {
        match &c.control {
            Control::Option { name, value } => {
                s.values
                    .entry(name.clone())
                    .or_default()
                    .push(value.clone());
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
    s
}

struct PadState {
    entry: Entry,
    source_account: String,
    used: BTreeSet<String>,
    applied: bool,
}
struct Engine {
    settings: Settings,
    accounts: BTreeMap<String, Account>,
    positions: Inventory,
    diagnostics: Vec<Diagnostic>,
    pads: BTreeMap<String, PadState>,
    generated: Vec<Entry>,
    commodities: BTreeSet<String>,
}
impl Engine {
    fn new(settings: Settings) -> Self {
        Self {
            settings,
            accounts: BTreeMap::new(),
            positions: BTreeMap::new(),
            diagnostics: vec![],
            pads: BTreeMap::new(),
            generated: vec![],
            commodities: BTreeSet::new(),
        }
    }
    fn error(&mut self, code: &str, message: impl Into<String>, source: &Source) {
        self.diagnostics
            .push(Diagnostic::error(code, message, source));
    }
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
        let declared: BTreeSet<_> = entries
            .iter()
            .filter_map(|e| match &e.directive {
                Directive::Open { account, .. } => Some(account.clone()),
                _ => None,
            })
            .collect();
        for entry in entries {
            let source = &entry.source;
            let date = entry.date;
            match &mut entry.directive {
                Directive::Open {
                    account,
                    currencies,
                    booking,
                } => {
                    if self.accounts.contains_key(account) {
                        self.error(
                            "account.duplicate_open",
                            "Account may only be opened once",
                            source,
                        );
                        continue;
                    }
                    if !self
                        .settings
                        .roots()
                        .iter()
                        .any(|root| account.starts_with(&format!("{root}:")))
                    {
                        self.error("account.root", "Account uses an unknown root", source);
                    }
                    let booking = booking.clone().unwrap_or_else(|| {
                        self.settings
                            .get("booking_method")
                            .unwrap_or("STRICT")
                            .into()
                    });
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
                    if let Some(a) = self.accounts.get_mut(account) {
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
                        self.check_account(
                            &p.account,
                            date,
                            p.units.currency.as_deref(),
                            &p.source,
                        );
                    }
                    // Stage only accounts this transaction can change. Keep the
                    // original lots intact until booking and balancing succeed.
                    let rounding = self.settings.rounding_account();
                    let mut working = Inventory::new();
                    for account in postings
                        .iter()
                        .map(|p| p.account.as_str())
                        .chain(rounding.as_deref())
                    {
                        if !working.contains_key(account)
                            && let Some(positions) = self.positions.get(account)
                        {
                            working.insert(account.to_owned(), positions.clone());
                        }
                    }
                    match transaction(postings, date, &mut working, &self.accounts, &self.settings)
                    {
                        Ok(resolved) => {
                            for p in &resolved {
                                self.check_account(
                                    &p.account,
                                    date,
                                    p.units.currency.as_deref(),
                                    &p.source,
                                );
                            }
                            *postings = resolved;
                            self.positions.extend(working);
                        }
                        Err((code, message, location)) => self.error(code, message, &location),
                    }
                }
                Directive::Balance {
                    account,
                    amount,
                    tolerance,
                } => {
                    self.check_account(account, date, Some(&amount.currency), source);
                    let tolerance = tolerance.clone().unwrap_or_else(|| {
                        let inferred = self.settings.tolerance(&amount.number, &amount.currency);
                        if amount.number.fractional_digit_count() > 0 {
                            inferred * Decimal::from(2)
                        } else {
                            inferred
                        }
                    });
                    if tolerance.is_negative() {
                        self.error(
                            "balance.tolerance",
                            "Balance tolerance must not be negative",
                            source,
                        );
                        continue;
                    }
                    let actual = balance(&self.positions, account, &amount.currency);
                    let delta = &amount.number - actual;
                    if padding {
                        if let Some(pad) = self.pads.get_mut(account)
                            && pad.used.insert(amount.currency.clone())
                            && delta.abs() > tolerance
                        {
                            if self
                                .positions
                                .iter()
                                .filter(|(a, _)| in_account(a, account))
                                .flat_map(|(_, p)| p)
                                .any(|p| p.units.currency == amount.currency && p.cost.is_some())
                            {
                                self.error(
                                    "pad.cost",
                                    "Cannot pad a commodity held at cost",
                                    source,
                                );
                                continue;
                            }
                            let pad = self.pads.get_mut(account).expect("present");
                            pad.applied = true;
                            let psource = pad.entry.source.clone();
                            let source_account = pad.source_account.clone();
                            let mut generated = pad.entry.clone();
                            generated.id = format!("{}:pad:{}", generated.id, amount.currency);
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
                                flag: "P".into(),
                                payee: None,
                                narration: "Balance padding".into(),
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
                    }
                    if padding {
                        let name = account.clone();
                        let source_account = source_account.clone();
                        if let Some(old) = self.pads.remove(&name)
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
                    if !declared.contains(account) {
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
}

pub fn in_account(name: &str, parent: &str) -> bool {
    name == parent
        || name
            .strip_prefix(parent)
            .is_some_and(|suffix| suffix.starts_with(':'))
}
fn balance(inv: &Inventory, account: &str, currency: &str) -> Decimal {
    // Descendants occupy one contiguous range, separate from the exact
    // account (a similarly named sibling may sort between the two).
    let prefix = format!("{account}:");
    inv.get(account)
        .into_iter()
        .chain(
            inv.range(prefix.clone()..)
                .take_while(|(name, _)| name.starts_with(&prefix))
                .map(|(_, lots)| lots),
        )
        .flatten()
        .filter(|p| p.units.currency == currency)
        .map(|p| p.units.number.clone())
        .sum()
}
fn plain_posting(account: &str, number: Decimal, currency: &str, source: &Source) -> Posting {
    Posting {
        source: source.clone(),
        flag: None,
        account: account.into(),
        units: Amount {
            number,
            currency: currency.into(),
        }
        .into(),
        cost: None,
        price: None,
        metadata: Metadata::new(),
        inferred: true,
    }
}
pub(crate) fn add_position(inv: &mut Inventory, position: Position) {
    let positions = inv.entry(position.account.clone()).or_default();
    if let Some(index) = positions
        .iter()
        .position(|p| p.units.currency == position.units.currency && p.cost == position.cost)
    {
        let units = &mut positions[index].units;
        units.number = context(&units.number + position.units.number);
        if units.number.is_zero() {
            positions.remove(index);
        }
    } else if !position.units.number.is_zero() {
        positions.push(position);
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
    let units = p.units.complete()?;
    if let Some(cost) = &p.cost {
        let mut number = context(units.number.clone() * cost.per.clone().unwrap_or_default());
        if let Some(total) = &cost.total {
            number += if units.number.is_negative() {
                -total
            } else {
                total.clone()
            };
        }
        if cost.per.is_none() && cost.total.is_none() {
            return None;
        }
        return Some(Amount {
            number,
            currency: cost.currency.clone()?,
        });
    }
    if let Some(price) = &p.price {
        let amount = price.amount.complete()?;
        return Some(Amount {
            number: if price.total {
                if units.number.is_negative() {
                    -amount.number
                } else {
                    amount.number
                }
            } else {
                context(units.number * amount.number)
            },
            currency: amount.currency,
        });
    }
    Some(units)
}
fn weight_currency(p: &Posting) -> Option<String> {
    if let Some(c) = &p.cost {
        c.currency.clone()
    } else if let Some(p) = &p.price {
        p.amount.currency.clone()
    } else {
        p.units.currency.clone()
    }
}
fn tolerances(postings: &[Posting], settings: &Settings) -> BTreeMap<String, Decimal> {
    let mut result: BTreeMap<String, Decimal> = BTreeMap::new();
    for p in postings {
        if let Some(u) = p.units.complete() {
            let t = settings.tolerance(&u.number, &u.currency);
            let entry = result.entry(u.currency.clone()).or_default();
            *entry = entry.clone().max(t.clone());
            if settings
                .get("infer_tolerance_from_cost")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
                && let Some(w) = weight(p)
                && !u.number.is_zero()
            {
                let other = t * divide(w.number, u.number).abs();
                let entry = result.entry(w.currency).or_default();
                *entry = entry.clone().max(other);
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
    let Some(price) = &p.price else {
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
    let price = p.price.as_mut().expect("present");
    price.amount.number = Some(rate);
    price.total = false;
    Ok(())
}

fn book(
    p: &Posting,
    date: NaiveDate,
    inv: &mut Inventory,
    method: &str,
) -> Result<Vec<Posting>, BookingError> {
    let Some(spec) = &p.cost else {
        return Ok(vec![p.clone()]);
    };
    let Some(units) = p.units.complete() else {
        return Ok(vec![p.clone()]);
    };
    if units.number.is_zero() {
        if spec.total.is_some() {
            return Err(fail(
                p,
                "cost.zero_units",
                "Total cost cannot be divided over zero units",
            ));
        }
        return Ok(vec![p.clone()]);
    }
    let effective_per = if spec.total.is_some() {
        concrete_cost(spec, &units, date).map(|c| c.number)
    } else {
        spec.per.clone()
    };
    let mut candidates: Vec<Position> = inv
        .get(&p.account)
        .into_iter()
        .flatten()
        .filter(|lot| {
            let Some(c) = &lot.cost else {
                return false;
            };
            lot.units.currency == units.currency
                && lot.units.number.is_negative() != units.number.is_negative()
                && spec.currency.as_ref().is_none_or(|v| v == &c.currency)
                && effective_per.as_ref().is_none_or(|v| v == &c.number)
                && spec.date.is_none_or(|v| v == c.date)
                && spec
                    .label
                    .as_ref()
                    .is_none_or(|v| Some(v) == c.label.as_ref())
        })
        .cloned()
        .collect();
    let available: Decimal = candidates.iter().map(|p| p.units.number.abs()).sum();
    if method == "NONE" || candidates.is_empty() {
        if let Some(cost) = concrete_cost(spec, &units, date) {
            let opposite = inv.get(&p.account).into_iter().flatten().any(|lot| {
                lot.units.currency == units.currency
                    && lot.units.number.is_negative() != units.number.is_negative()
                    && lot.cost.is_some()
            });
            if method != "NONE" && opposite {
                return Err(fail(
                    p,
                    "booking.no_match",
                    "No existing lot matches the reduction",
                ));
            }
            let mut resolved = p.clone();
            resolved.cost = Some(cost_spec(&cost));
            add_position(
                inv,
                Position {
                    account: p.account.clone(),
                    units,
                    cost: Some(cost),
                },
            );
            return Ok(vec![resolved]);
        }
        // An acquisition with missing cost is completed by transaction interpolation.
        return Ok(vec![p.clone()]);
    }
    let needed = units.number.abs();
    if available < needed {
        return Err(fail(
            p,
            "booking.insufficient",
            "Reduction exceeds the units in matching lots",
        ));
    }
    candidates.sort_by_key(|p| p.cost.as_ref().map(|c| c.date));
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
        let total: Decimal = candidates
            .iter()
            .map(|p| p.units.number.abs() * p.cost.as_ref().expect("costed").number.clone())
            .sum();
        let cost = Cost {
            number: divide(total, available.clone()),
            currency: currencies.into_iter().next().expect("one"),
            date: candidates[0].cost.as_ref().expect("costed").date,
            label: None,
        };
        for lot in &candidates {
            let mut inverse = lot.clone();
            inverse.units.number = -inverse.units.number;
            add_position(inv, inverse);
        }
        let signed = if units.number.is_negative() {
            available
        } else {
            -available
        };
        add_position(
            inv,
            Position {
                account: p.account.clone(),
                units: Amount {
                    number: signed,
                    currency: units.currency.clone(),
                },
                cost: Some(cost.clone()),
            },
        );
        candidates = vec![Position {
            account: p.account.clone(),
            units: Amount {
                number: -units.number.signum() * needed.clone(),
                currency: units.currency.clone(),
            },
            cost: Some(cost),
        }];
    }
    let mut remaining = needed;
    let mut result = vec![];
    for lot in candidates {
        if remaining.is_zero() {
            break;
        }
        let count = remaining.clone().min(lot.units.number.abs());
        remaining -= count.clone();
        let number = if units.number.is_negative() {
            -count
        } else {
            count
        };
        let cost = lot.cost.expect("candidate has cost");
        let mut resolved = p.clone();
        resolved.units.number = Some(number.clone());
        resolved.cost = Some(cost_spec(&cost));
        // Total price must be apportioned when a posting is split between lots.
        if let Some(price) = &mut resolved.price
            && price.total
            && let Some(total) = &price.amount.number
        {
            price.amount.number = Some(divide(total * number.abs(), units.number.abs()));
        }
        add_position(
            inv,
            Position {
                account: p.account.clone(),
                units: Amount {
                    number,
                    currency: units.currency.clone(),
                },
                cost: Some(cost),
            },
        );
        result.push(resolved);
    }
    Ok(result)
}

fn transaction(
    postings: &[Posting],
    date: NaiveDate,
    inventory: &mut Inventory,
    accounts: &BTreeMap<String, Account>,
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
    let mut resolved = Vec::new();
    let mut booked = Vec::new();
    let known_currencies: BTreeSet<String> = postings.iter().filter_map(weight_currency).collect();
    for original in postings {
        let mut p = original.clone();
        normalize_price(&mut p)?;
        if p.units.number.is_some()
            && p.units.currency.is_none()
            && p.cost.is_none()
            && p.price.is_none()
            && known_currencies.len() == 1
        {
            p.units.currency = known_currencies.first().cloned();
            p.inferred = true;
        }
        if let Some(c) = &mut p.cost
            && c.currency.is_none()
            && (c.per.is_some() || c.total.is_some())
        {
            let other: BTreeSet<_> = postings
                .iter()
                .filter(|q| q.account != p.account)
                .filter_map(weight_currency)
                .collect();
            if other.len() == 1 {
                c.currency = other.first().cloned();
                p.inferred = true;
            }
        }
        if let Some(c) = &p.cost
            && (c.per.as_ref().is_some_and(Signed::is_negative)
                || c.total.as_ref().is_some_and(Signed::is_negative))
        {
            return Err(fail(
                &p,
                "cost.negative",
                "Cost amounts must be nonnegative",
            ));
        }
        if p.price
            .as_ref()
            .and_then(|p| p.amount.number.as_ref())
            .is_some_and(Signed::is_negative)
        {
            return Err(fail(
                &p,
                "price.negative",
                "Price amounts must be nonnegative",
            ));
        }
        if p.cost.is_none() {
            resolved.push(p);
            booked.push(false);
            continue;
        }
        let method = accounts
            .get(&p.account)
            .map_or("STRICT", |a| a.booking.as_str());
        let pieces = book(&p, date, inventory, method)?;
        for piece in pieces {
            let is_booked = piece
                .cost
                .as_ref()
                .is_some_and(|c| c.per.is_some() && c.currency.is_some() && c.date.is_some())
                && piece.units.number.is_some()
                && piece.units.currency.is_some();
            resolved.push(piece);
            booked.push(is_booked);
        }
    }
    let mut residual: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut unknown = vec![];
    for (i, p) in resolved.iter().enumerate() {
        if let Some(w) = weight(p) {
            let number = residual.entry(w.currency).or_default();
            *number = context(number.clone() + w.number);
        } else {
            unknown.push(i);
        }
    }
    let mut used = BTreeSet::new();
    let mut extra = vec![];
    let mut removed = BTreeSet::new();
    for &i in &unknown {
        let original = resolved[i].clone();
        let p = &original;
        let currency = weight_currency(p);
        if unknown
            .iter()
            .filter(|&&j| weight_currency(&resolved[j]) == currency)
            .count()
            > 1
        {
            return Err(fail(
                p,
                "interpolation.ambiguous",
                "Multiple incomplete postings in the same currency group",
            ));
        }
        let currencies: Vec<String> = if let Some(c) = currency {
            vec![c]
        } else {
            residual
                .keys()
                .filter(|c| {
                    !residual.get(*c).is_some_and(Zero::is_zero)
                        && !used.contains(*c)
                        && !unknown
                            .iter()
                            .any(|&j| j != i && weight_currency(&resolved[j]).as_ref() == Some(*c))
                })
                .cloned()
                .collect()
        };
        if currencies.is_empty()
            && p.units.number.is_none()
            && p.units.currency.is_none()
            && p.cost.is_none()
            && p.price.is_none()
            && !residual.is_empty()
        {
            removed.insert(i);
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
            if !used.insert(currency.clone()) {
                return Err(fail(
                    p,
                    "interpolation.ambiguous",
                    "Cannot solve multiple unknowns in one currency",
                ));
            }
            let wanted = -residual.get(currency).cloned().unwrap_or_default();
            let mut p = original.clone();
            p.inferred = true;
            if p.units.number.is_none() {
                if p.units.currency.is_none() && (p.cost.is_some() || p.price.is_some()) {
                    return Err(fail(
                        &p,
                        "interpolation.currency",
                        "Units currency required for cost/price interpolation",
                    ));
                }
                if let Some(cost) = &p.cost {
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
                } else if let Some(price) = &p.price {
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
                        wanted.with_scale_round(
                            (t * Decimal::from(2))
                                .normalized()
                                .fractional_digit_count()
                                .max(0),
                            RoundingMode::HalfEven,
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
                let cost = p.cost.as_mut().expect("present");
                cost.currency = Some(currency.clone());
                cost.per = Some(divide(wanted, units));
                cost.total = None;
                if cost.per.as_ref().is_some_and(Signed::is_negative) {
                    return Err(fail(&p, "cost.negative", "Inferred cost would be negative"));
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
                    wanted * units.signum()
                } else {
                    divide(wanted, units)
                });
                if price
                    .amount
                    .number
                    .as_ref()
                    .is_some_and(Signed::is_negative)
                {
                    return Err(fail(
                        &p,
                        "price.negative",
                        "Inferred price would be negative",
                    ));
                }
                p.price = Some(price);
            } else if p.units.currency.is_none() {
                p.units.currency = Some(currency.clone());
            } else {
                return Err(fail(
                    &p,
                    "interpolation.unsolved",
                    "Incomplete posting cannot be resolved",
                ));
            }
            if j == 0 {
                resolved[i] = p;
            } else {
                extra.push(p);
            }
        }
    }
    booked.extend(std::iter::repeat_n(false, extra.len()));
    resolved.extend(extra);
    for i in (0..resolved.len()).rev() {
        if removed.contains(&i)
            || (resolved[i].inferred
                && resolved[i].units.number.as_ref().is_some_and(Zero::is_zero)
                && resolved[i].cost.is_none()
                && resolved[i].price.is_none())
        {
            resolved.remove(i);
            booked.remove(i);
        }
    }
    let mut final_postings = Vec::new();
    for (mut p, already_booked) in resolved.into_iter().zip(booked) {
        normalize_price(&mut p)?;
        if already_booked {
            final_postings.push(p);
            continue;
        }
        let units = p.units.complete().ok_or_else(|| {
            fail(
                &p,
                "interpolation.unsolved",
                "Incomplete units remain after interpolation",
            )
        })?;
        if p.cost.is_some() {
            let method = accounts
                .get(&p.account)
                .map_or("STRICT", |a| a.booking.as_str());
            let pieces = book(&p, date, inventory, method)?;
            if pieces.iter().any(|piece| {
                piece
                    .cost
                    .as_ref()
                    .is_none_or(|c| c.per.is_none() || c.currency.is_none() || c.date.is_none())
            }) {
                return Err(fail(
                    &p,
                    "interpolation.unsolved",
                    "Cannot resolve interpolated lot; specify units and cost",
                ));
            }
            final_postings.extend(pieces);
        } else {
            add_position(
                inventory,
                Position {
                    account: p.account.clone(),
                    units,
                    cost: None,
                },
            );
            final_postings.push(p);
        }
    }
    let mut resolved = final_postings;
    let mut residual: BTreeMap<String, Decimal> = BTreeMap::new();
    for p in &resolved {
        let w = weight(p).ok_or_else(|| {
            fail(
                p,
                "interpolation.unsolved",
                "Cannot determine posting weight",
            )
        })?;
        let number = residual.entry(w.currency).or_default();
        *number = context(number.clone() + w.number);
    }
    for (currency, number) in residual {
        if number.abs() > tol(&currency) {
            return Err(fail(
                &resolved[0],
                "transaction.unbalanced",
                &format!("Transaction has residual {number} {currency}"),
            ));
        }
        if !number.is_zero()
            && let Some(account) = settings.rounding_account()
        {
            let p = plain_posting(&account, -number, &currency, &resolved[0].source);
            add_position(
                inventory,
                Position {
                    account,
                    units: p.units.complete().expect("complete"),
                    cost: None,
                },
            );
            resolved.push(p);
        }
    }
    Ok(resolved)
}

pub fn evaluate(mut parsed: Parsed, files: Vec<String>, revision: String) -> Snapshot {
    let settings = settings(&parsed.configuration, &mut parsed.diagnostics);
    parsed
        .entries
        .sort_by_key(|e| (e.date, e.directive.order(), e.source.line));
    let has_pads = parsed
        .entries
        .iter()
        .any(|e| matches!(e.directive, Directive::Pad { .. }));
    if has_pads {
        let mut planner = Engine::new(settings.clone());
        let mut trial = parsed.entries.clone();
        planner.run(&mut trial, true);
        parsed.entries.extend(planner.generated);
        parsed
            .entries
            .sort_by_key(|e| (e.date, e.directive.order(), e.source.line));
        parsed.diagnostics.extend(
            planner
                .diagnostics
                .into_iter()
                .filter(|d| d.code.starts_with("pad.")),
        );
    }
    let mut engine = Engine::new(settings.clone());
    engine.run(&mut parsed.entries, false);
    parsed.diagnostics.extend(engine.diagnostics);
    // An account error may be observed both before and after interpolation.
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
    let positions: Vec<_> = engine.positions.into_values().flatten().collect();
    let mut balances: Balances = BTreeMap::new();
    for p in &positions {
        *balances
            .entry(p.account.clone())
            .or_default()
            .entry(p.units.currency.clone())
            .or_default() += p.units.number.clone();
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
        accounts: engine.accounts,
        balances,
        positions,
        options: settings.values,
    }
}
