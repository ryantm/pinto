//! Financial reports over validated, booked entries. All valuation uses decimals.
use crate::{engine, model::*};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Interval {
    #[default]
    Month,
    Quarter,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    #[default]
    Market,
    Cost,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub currency: Option<String>,
    pub as_of: Option<NaiveDate>,
    pub from: Option<NaiveDate>,
    #[serde(default)]
    pub interval: Interval,
    #[serde(default)]
    pub basis: Basis,
    #[serde(default)]
    pub balance_only: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Value {
    /// None means at least one remaining exposure cannot be converted.
    pub amount: Option<Decimal>,
    pub known: Decimal,
    pub unpriced: BTreeMap<SharedStr, Decimal>,
    pub cost_fallback: BTreeSet<SharedStr>,
}
impl Default for Value {
    fn default() -> Self {
        Self {
            amount: Some(Decimal::zero()),
            known: Decimal::zero(),
            unpriced: BTreeMap::new(),
            cost_fallback: BTreeSet::new(),
        }
    }
}
impl Value {
    fn priced(amount: Decimal) -> Self {
        Self {
            amount: Some(amount.clone()),
            known: amount,
            ..Self::default()
        }
    }
    fn missing(amount: &Amount) -> Self {
        Self {
            amount: None,
            unpriced: BTreeMap::from([(amount.currency.clone(), amount.number.clone())]),
            ..Self::default()
        }
    }
    fn add(&mut self, other: &Self) {
        self.known = context(&self.known + &other.known);
        if !other.unpriced.is_empty() {
            for (currency, number) in &other.unpriced {
                if let Some(v) = self.unpriced.get_mut(currency.as_str()) {
                    *v = context(&*v + number);
                } else {
                    self.unpriced
                        .insert(currency.clone(), context(number.clone()));
                }
            }
            self.unpriced.retain(|_, n| !n.is_zero());
        }
        if !other.cost_fallback.is_empty() {
            self.cost_fallback
                .extend(other.cost_fallback.iter().cloned());
        }
        self.amount = self.unpriced.is_empty().then(|| self.known.clone());
    }
    fn negated(mut self) -> Self {
        self.amount = self.amount.map(|n| -n);
        self.known = -self.known;
        for number in self.unpriced.values_mut() {
            *number = -&*number;
        }
        self
    }
}
#[derive(Debug, Serialize)]
pub struct Row {
    pub account: String,
    pub label: String,
    pub depth: usize,
    pub has_children: bool,
    pub value: Value,
}
#[derive(Debug, Serialize)]
pub struct Section {
    pub total: Value,
    pub rows: Vec<Row>,
}
#[derive(Debug, Serialize)]
pub struct BalanceSheet {
    pub assets: Section,
    pub liabilities: Section,
    pub net_worth: Value,
}
#[derive(Debug, Serialize)]
pub struct Period {
    pub label: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub partial: bool,
    pub assets: Value,
    pub liabilities: Value,
    pub net_worth: Value,
    pub income: Section,
    pub expenses: Section,
    pub net_income: Value,
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub revision: String,
    pub valid: bool,
    pub title: String,
    pub currency: String,
    pub currencies: Vec<String>,
    pub as_of: NaiveDate,
    pub from: NaiveDate,
    pub first_date: Option<NaiveDate>,
    pub interval: Interval,
    pub basis: Basis,
    pub balance_sheet: BalanceSheet,
    pub periods: Vec<Period>,
}

#[derive(Clone)]
enum EdgeRate {
    Direct(Decimal),
    /// Reciprocal `1 / denom`, computed lazily only if BFS actually traverses this edge.
    Inverse(Decimal),
}

/// Latest dated quotes, including reciprocal edges. Breadth-first conversion
/// chooses the fewest hops, with deterministic currency ordering for ties.
#[derive(Default)]
struct Rates {
    edges: BTreeMap<SharedStr, BTreeMap<SharedStr, EdgeRate>>,
    to_target: BTreeMap<SharedStr, Decimal>,
}
impl Rates {
    fn observe(&mut self, source: &SharedStr, amount: &Amount) {
        if source == &amount.currency {
            return;
        }
        let fwd = if let Some(m) = self.edges.get_mut(amount.currency.as_str()) {
            m
        } else {
            self.edges.entry(amount.currency.clone()).or_default()
        };
        fwd.insert(source.clone(), EdgeRate::Direct(amount.number.clone()));
        let reverse = if let Some(m) = self.edges.get_mut(source.as_str()) {
            m
        } else {
            self.edges.entry(source.clone()).or_default()
        };
        reverse.remove(amount.currency.as_str());
        if !amount.number.is_zero() {
            reverse.insert(
                amount.currency.clone(),
                EdgeRate::Inverse(amount.number.clone()),
            );
        }
        self.to_target.clear();
    }
    fn rate(&mut self, source: &str, target: &str) -> Option<&Decimal> {
        if self.to_target.is_empty() {
            let target_s = SharedStr::from(target);
            self.to_target.insert(target_s.clone(), Decimal::from(1));
            let mut queue = VecDeque::from([target_s]);
            while let Some(currency) = queue.pop_front() {
                let cur_rate = self.to_target[currency.as_str()].clone();
                if let Some(neighbors) = self.edges.get(currency.as_str()) {
                    for (neighbor, edge) in neighbors {
                        if !self.to_target.contains_key(neighbor.as_str()) {
                            let step = match edge {
                                EdgeRate::Direct(r) => context(r * &cur_rate),
                                EdgeRate::Inverse(denom) => {
                                    let inv = divide(Decimal::from(1), denom.clone());
                                    context(&inv * &cur_rate)
                                }
                            };
                            self.to_target.insert(neighbor.clone(), step);
                            queue.push_back(neighbor.clone());
                        }
                    }
                }
            }
        }
        self.to_target.get(source)
    }
    fn convert(&mut self, amount: &Amount, target: &str) -> Value {
        if amount.number.is_zero() {
            return Value::default();
        }
        if amount.currency == target {
            return Value::priced(context(amount.number.clone()));
        }
        match self.rate(&amount.currency, target) {
            Some(rate) => Value::priced(context(&amount.number * rate)),
            None => Value::missing(amount),
        }
    }
    fn position(&mut self, p: &Position, target: &str, basis: Basis) -> Value {
        if basis == Basis::Market {
            let market = self.convert(&p.units, target);
            if market.amount.is_some() {
                return market;
            }
        }
        if let Some(cost) = p.cost.as_deref() {
            let mut result = self.convert(
                &Amount {
                    number: context(&p.units.number * &cost.number),
                    currency: cost.currency.clone(),
                },
                target,
            );
            if basis == Basis::Market && result.amount.is_some() {
                result.cost_fallback.insert(p.units.currency.clone());
            }
            return result;
        }
        self.convert(&p.units, target)
    }
    fn flow(&mut self, posting: &Posting, target: &str) -> Result<Value, String> {
        let amount =
            engine::weight(posting).ok_or("Unresolved income or expense posting in report")?;
        Ok(self.convert(&amount, target))
    }
}
#[inline]
fn within(account: &str, root: &str) -> bool {
    account == root
        || account
            .strip_prefix(root)
            .is_some_and(|s| s.starts_with(':'))
}
fn root(snapshot: &Snapshot, name: &str) -> String {
    snapshot
        .options
        .get(&format!("name_{}", name.to_lowercase()))
        .and_then(|v| v.last())
        .cloned()
        .unwrap_or_else(|| name.to_owned())
}
fn section(values: BTreeMap<SharedStr, Value>, root: &str) -> Section {
    let mut total = Value::default();
    let mut rolled: BTreeMap<String, Value> = BTreeMap::new();
    let mut parents = BTreeSet::new();
    for (account, value) in values {
        if value.known.is_zero() && value.unpriced.is_empty() {
            continue;
        }
        total.add(&value);
        let mut name = account.as_str();
        loop {
            if let Some(existing) = rolled.get_mut(name) {
                existing.add(&value);
            } else {
                let mut v = Value::default();
                v.add(&value);
                rolled.insert(name.to_owned(), v);
            }
            let Some((parent, _)) = name.rsplit_once(':') else {
                break;
            };
            if parent == root {
                break;
            }
            if !parents.contains(parent) {
                parents.insert(parent.to_owned());
            }
            name = parent;
        }
    }
    let rows = rolled
        .into_iter()
        .map(|(account, value)| Row {
            label: account.rsplit(':').next().unwrap_or(&account).to_owned(),
            depth: account.matches(':').count().saturating_sub(1),
            has_children: parents.contains(&account),
            account,
            value,
        })
        .collect();
    Section { total, rows }
}
fn balance_sheet_from_positions<'a>(
    positions: impl Iterator<Item = &'a Position>,
    rates: &mut Rates,
    currency: &str,
    basis: Basis,
    assets_root: &str,
    liabilities_root: &str,
) -> BalanceSheet {
    let mut assets = BTreeMap::<SharedStr, Value>::new();
    let mut liabilities = BTreeMap::<SharedStr, Value>::new();
    for p in positions {
        let (values, sign) = if within(&p.account, assets_root) {
            (&mut assets, false)
        } else if within(&p.account, liabilities_root) {
            (&mut liabilities, true)
        } else {
            continue;
        };
        let mut value = rates.position(p, currency, basis);
        if sign {
            value = value.negated();
        }
        if let Some(total) = values.get_mut(p.account.as_str()) {
            total.add(&value);
        } else {
            let mut total = Value::default();
            total.add(&value);
            values.insert(p.account.clone(), total);
        }
    }
    let assets = section(assets, assets_root);
    let liabilities = section(liabilities, liabilities_root);
    let mut net_worth = assets.total.clone();
    net_worth.add(&liabilities.total.clone().negated());
    BalanceSheet {
        assets,
        liabilities,
        net_worth,
    }
}
fn value_account(
    lots: &engine::AccountLots,
    rates: &mut Rates,
    currency: &str,
    basis: Basis,
    negate: bool,
) -> Value {
    let mut total = Value::default();
    for p in lots.iter() {
        let mut value = rates.position(p, currency, basis);
        if negate {
            value = value.negated();
        }
        total.add(&value);
    }
    total
}

#[allow(clippy::too_many_arguments)]
fn balance_sheet_cached(
    inventory: &engine::Inventory,
    cached_assets: &mut BTreeMap<SharedStr, Value>,
    cached_liabilities: &mut BTreeMap<SharedStr, Value>,
    dirty: &mut HashSet<SharedStr, FastBuildHasher>,
    rates_changed: bool,
    rates: &mut Rates,
    currency: &str,
    basis: Basis,
    assets_root: &str,
    liabilities_root: &str,
) -> BalanceSheet {
    if rates_changed {
        cached_assets.clear();
        cached_liabilities.clear();
        for (acct, lots) in inventory {
            if within(acct, assets_root) {
                cached_assets.insert(
                    acct.clone(),
                    value_account(lots, rates, currency, basis, false),
                );
            } else if within(acct, liabilities_root) {
                cached_liabilities.insert(
                    acct.clone(),
                    value_account(lots, rates, currency, basis, true),
                );
            }
        }
    } else {
        for acct in dirty.iter() {
            let lots = inventory.get(acct.as_str());
            if within(acct, assets_root) {
                if let Some(lots) = lots {
                    cached_assets.insert(
                        acct.clone(),
                        value_account(lots, rates, currency, basis, false),
                    );
                } else {
                    cached_assets.remove(acct.as_str());
                }
            } else if within(acct, liabilities_root) {
                if let Some(lots) = lots {
                    cached_liabilities.insert(
                        acct.clone(),
                        value_account(lots, rates, currency, basis, true),
                    );
                } else {
                    cached_liabilities.remove(acct.as_str());
                }
            }
        }
    }
    dirty.clear();
    let assets = section(cached_assets.clone(), assets_root);
    let liabilities = section(cached_liabilities.clone(), liabilities_root);
    let mut net_worth = assets.total.clone();
    net_worth.add(&liabilities.total.clone().negated());
    BalanceSheet {
        assets,
        liabilities,
        net_worth,
    }
}
fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("first day")
}
fn boundary(date: NaiveDate, interval: Interval) -> NaiveDate {
    match interval {
        Interval::Month => month_start(date),
        Interval::Quarter => {
            NaiveDate::from_ymd_opt(date.year(), ((date.month() - 1) / 3) * 3 + 1, 1)
                .expect("quarter start")
        }
    }
}
pub fn build(snapshot: &Snapshot, query: Query) -> Result<Report, String> {
    if !snapshot.valid {
        return Err("Fix ledger errors before viewing financial reports.".into());
    }
    let as_of = query.as_of.unwrap_or_else(|| Local::now().date_naive());
    if !(1..=9998).contains(&as_of.year()) {
        return Err("as_of must be between years 1 and 9998".into());
    }
    let first_date = snapshot
        .entries
        .iter()
        .find(|e| matches!(e.directive, Directive::Transaction { .. }))
        .map(|e| e.date);
    let from = query
        .from
        .unwrap_or_else(|| month_start(as_of.checked_sub_months(Months::new(11)).unwrap_or(as_of)));
    if from > as_of || from.year() < 1 {
        return Err("from must be a positive-year date on or before as_of".into());
    }
    if (as_of.year() - from.year()) * 12 + as_of.month() as i32 - from.month() as i32 >= 600 {
        return Err("Choose a report range shorter than 50 years".into());
    }
    let mut frequencies: HashMap<&str, usize, FastBuildHasher> = HashMap::default();
    for entry in &snapshot.entries {
        match &entry.directive {
            Directive::Transaction { postings, .. } => {
                for p in postings {
                    if let Some(c) = p.units.currency.as_deref() {
                        *frequencies.entry(c).or_default() += 1;
                    }
                    if let Some(c) = p.cost.as_deref().and_then(|cost| cost.currency.as_deref()) {
                        frequencies.entry(c).or_default();
                    }
                    if let Some(c) = p
                        .price
                        .as_deref()
                        .and_then(|price| price.amount.currency.as_deref())
                    {
                        frequencies.entry(c).or_default();
                    }
                }
            }
            Directive::Price { currency, amount } => {
                frequencies.entry(currency.as_str()).or_default();
                frequencies.entry(amount.currency.as_str()).or_default();
            }
            _ => {}
        }
    }
    let mut freq_sorted: Vec<(&str, usize)> = frequencies.into_iter().collect();
    freq_sorted.sort_by_key(|(c, _)| *c);
    let preferred = snapshot
        .options
        .get("operating_currency")
        .cloned()
        .unwrap_or_default();
    let default_currency = preferred
        .first()
        .cloned()
        .or_else(|| {
            freq_sorted
                .iter()
                .max_by_key(|(_, n)| *n)
                .map(|(c, _)| (*c).to_owned())
        })
        .unwrap_or_else(|| "USD".into());
    let mut currencies = preferred;
    for &(c, _) in &freq_sorted {
        if !currencies.iter().any(|existing| existing == c) {
            currencies.push(c.to_owned());
        }
    }
    if currencies.is_empty() {
        currencies.push(default_currency.clone());
    }
    let currency = query.currency.unwrap_or(default_currency);
    if !currencies.contains(&currency) {
        return Err("Currency must occur in the ledger or its operating_currency options".into());
    }
    let (assets_root, liabilities_root, income_root, expenses_root) = (
        root(snapshot, "Assets"),
        root(snapshot, "Liabilities"),
        root(snapshot, "Income"),
        root(snapshot, "Expenses"),
    );

    // Fast path: when balance_only is requested at or after the final ledger entry,
    // snapshot.positions already holds the exact final inventory.
    if query.balance_only && snapshot.entries.last().is_none_or(|e| e.date <= as_of) {
        let mut rates = Rates::default();
        for entry in &snapshot.entries {
            if let Directive::Price { currency, amount } = &entry.directive {
                rates.observe(currency, amount);
            }
        }
        let sheet = balance_sheet_from_positions(
            snapshot.positions.iter(),
            &mut rates,
            &currency,
            query.basis,
            &assets_root,
            &liabilities_root,
        );
        return Ok(Report {
            schema_version: 1,
            revision: snapshot.revision.clone(),
            valid: true,
            title: snapshot
                .options
                .get("title")
                .and_then(|v| v.last())
                .cloned()
                .unwrap_or_else(|| "Your ledger".into()),
            currency,
            currencies,
            as_of,
            from,
            first_date,
            interval: query.interval,
            basis: query.basis,
            balance_sheet: sheet,
            periods: vec![],
        });
    }

    let mut inventory = engine::Inventory::new();
    let mut cached_assets = BTreeMap::<SharedStr, Value>::new();
    let mut cached_liabilities = BTreeMap::<SharedStr, Value>::new();
    let mut dirty_accounts = HashSet::<SharedStr, FastBuildHasher>::default();
    let mut rates = Rates::default();
    let mut index = 0;
    let mut periods = vec![];
    let mut period_start = boundary(
        if query.balance_only { as_of } else { from },
        query.interval,
    );
    let mut sheet;
    loop {
        let next = period_start
            .checked_add_months(Months::new(if query.interval == Interval::Month {
                1
            } else {
                3
            }))
            .ok_or("Report date overflow")?;
        let full_end = next
            .checked_sub_days(Days::new(1))
            .ok_or("Report date overflow")?;
        let start = period_start.max(from);
        let end = full_end.min(as_of);
        let mut income = BTreeMap::<SharedStr, Value>::new();
        let mut expenses = BTreeMap::<SharedStr, Value>::new();
        let mut rates_changed = false;
        while let Some(entry) = snapshot.entries.get(index).filter(|e| e.date <= end) {
            match &entry.directive {
                Directive::Price { currency, amount } => {
                    rates.observe(currency, amount);
                    rates_changed = true;
                }
                Directive::Transaction { postings, .. } => {
                    for p in postings {
                        if !query.balance_only && entry.date >= start {
                            if within(&p.account, &income_root) {
                                let v = rates.flow(p, &currency)?.negated();
                                if let Some(acc) = income.get_mut(p.account.as_str()) {
                                    acc.add(&v);
                                } else {
                                    let mut acc = Value::default();
                                    acc.add(&v);
                                    income.insert(p.account.clone(), acc);
                                }
                            } else if within(&p.account, &expenses_root) {
                                let v = rates.flow(p, &currency)?;
                                if let Some(acc) = expenses.get_mut(p.account.as_str()) {
                                    acc.add(&v);
                                } else {
                                    let mut acc = Value::default();
                                    acc.add(&v);
                                    expenses.insert(p.account.clone(), acc);
                                }
                            }
                        }
                        if within(&p.account, &assets_root) || within(&p.account, &liabilities_root)
                        {
                            let method = snapshot
                                .accounts
                                .get(p.account.as_str())
                                .map_or("STRICT", |a| a.booking.as_str());
                            let merge = p.cost.as_deref().is_some_and(|c| c.merge);
                            dirty_accounts.insert(p.account.clone());
                            engine::replay_position(
                                &mut inventory,
                                Position {
                                    account: p.account.clone(),
                                    units: p
                                        .units
                                        .complete()
                                        .ok_or("Unresolved posting in report")?,
                                    cost: p
                                        .cost
                                        .as_deref()
                                        .map(|c| {
                                            Ok::<_, String>(Box::new(Cost {
                                                number: c
                                                    .per
                                                    .clone()
                                                    .ok_or("Unresolved cost in report")?,
                                                currency: c
                                                    .currency
                                                    .clone()
                                                    .ok_or("Unresolved cost currency in report")?,
                                                date: c.date.unwrap_or(entry.date),
                                                label: c.label.clone(),
                                            }))
                                        })
                                        .transpose()?,
                                },
                                method,
                                merge,
                            );
                        }
                    }
                }
                _ => {}
            }
            index += 1;
        }
        sheet = balance_sheet_cached(
            &inventory,
            &mut cached_assets,
            &mut cached_liabilities,
            &mut dirty_accounts,
            rates_changed,
            &mut rates,
            &currency,
            query.basis,
            &assets_root,
            &liabilities_root,
        );
        if query.balance_only {
            break;
        }
        let income = section(income, &income_root);
        let expenses = section(expenses, &expenses_root);
        let mut net_income = income.total.clone();
        net_income.add(&expenses.total.clone().negated());
        periods.push(Period {
            label: match query.interval {
                Interval::Month => period_start.format("%Y-%m").to_string(),
                Interval::Quarter => format!(
                    "{} Q{}",
                    period_start.year(),
                    (period_start.month() - 1) / 3 + 1
                ),
            },
            start,
            end,
            partial: start != period_start || end != full_end,
            assets: sheet.assets.total.clone(),
            liabilities: sheet.liabilities.total.clone(),
            net_worth: sheet.net_worth.clone(),
            income,
            expenses,
            net_income,
        });
        if end == as_of {
            break;
        }
        period_start = next;
    }
    Ok(Report {
        schema_version: 1,
        revision: snapshot.revision.clone(),
        valid: true,
        title: snapshot
            .options
            .get("title")
            .and_then(|v| v.last())
            .cloned()
            .unwrap_or_else(|| "Your ledger".into()),
        currency,
        currencies,
        as_of,
        from,
        first_date,
        interval: query.interval,
        basis: query.basis,
        balance_sheet: sheet,
        periods,
    })
}
