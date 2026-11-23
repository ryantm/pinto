mod lex;
use crate::model::*;
use bigdecimal::Zero;
use lex::{Token, TokenKind as T};
use std::collections::{BTreeMap, BTreeSet};

pub use lex::date;

type Result<T> = std::result::Result<T, String>;
struct Cursor<'a> {
    tokens: &'a [Token],
    pos: usize,
    depth: usize,
}
impl<'a> Cursor<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self {
            tokens,
            pos: 0,
            depth: 0,
        }
    }
    fn peek(&self) -> Option<&T> {
        self.tokens.get(self.pos).map(|t| &t.kind)
    }
    fn next(&mut self) -> Result<T> {
        let t = self.peek().cloned().ok_or("Unexpected end of line")?;
        self.pos += 1;
        Ok(t)
    }
    fn symbol(&mut self, s: char) -> bool {
        if self.peek() == Some(&T::Symbol(s)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_symbol(&mut self, s: char) -> Result<()> {
        if self.symbol(s) {
            Ok(())
        } else {
            Err(format!("Expected '{s}'"))
        }
    }
    fn done(&self) -> Result<()> {
        if self.pos == self.tokens.len() {
            Ok(())
        } else {
            Err("Unexpected trailing input".into())
        }
    }
    fn string(&mut self) -> Result<String> {
        match self.next()? {
            T::String(s) => Ok(s),
            _ => Err("Expected a quoted string".into()),
        }
    }
    fn word(&mut self) -> Result<String> {
        match self.next()? {
            T::Word(s) => Ok(s),
            _ => Err("Expected an identifier".into()),
        }
    }
    fn account(&mut self) -> Result<String> {
        let s = self.word()?;
        if valid_account(&s) {
            Ok(s)
        } else {
            Err("Invalid account name".into())
        }
    }
    fn currency(&mut self) -> Result<String> {
        let s = self.word()?;
        if valid_currency(&s) {
            Ok(s)
        } else {
            Err("Invalid currency symbol".into())
        }
    }
    fn is_number(&self) -> bool {
        matches!(self.peek(), Some(T::Number(_) | T::Symbol('+' | '-' | '(')))
    }
    fn expression(&mut self, min: u8) -> Result<Decimal> {
        self.depth += 1;
        if self.depth > 128 {
            return Err("Expression nesting exceeds 128".into());
        }
        let mut left = match self.next()? {
            T::Number(n) => n,
            T::Symbol('+') => self.expression(3)?,
            T::Symbol('-') => -self.expression(3)?,
            T::Symbol('(') => {
                let n = self.expression(0)?;
                self.expect_symbol(')')?;
                n
            }
            _ => return Err("Expected a decimal expression".into()),
        };
        loop {
            let (op, precedence) = match self.peek() {
                Some(T::Symbol(op @ ('+' | '-'))) => (*op, 1),
                Some(T::Symbol(op @ ('*' | '/'))) => (*op, 2),
                _ => break,
            };
            if precedence < min {
                break;
            }
            self.pos += 1;
            let right = self.expression(precedence + 1)?;
            left = match op {
                '+' => left + right,
                '-' => left - right,
                '*' => left * right,
                '/' => {
                    if right.is_zero() {
                        return Err("Division by zero".into());
                    }
                    divide(left, right)
                }
                _ => unreachable!(),
            };
        }
        self.depth -= 1;
        Ok(left)
    }
    fn amount_spec(&mut self) -> Result<AmountSpec> {
        let number = if self.is_number() {
            Some(self.expression(0)?)
        } else {
            self.symbol('?');
            None
        };
        let currency = if matches!(self.peek(),Some(T::Word(s)) if valid_currency(s)) {
            Some(self.currency()?)
        } else {
            self.symbol('?');
            None
        };
        Ok(AmountSpec { number, currency })
    }
    fn amount(&mut self) -> Result<Amount> {
        self.amount_spec()?
            .complete()
            .ok_or("Expected a number and currency".into())
    }
    fn value(&mut self) -> Result<Value> {
        if self.is_number() {
            let n = self.expression(0)?;
            return if matches!(self.peek(),Some(T::Word(s)) if valid_currency(s) && s!="TRUE" && s!="FALSE" && s!="NULL")
            {
                Ok(Value::Amount(Amount {
                    number: n,
                    currency: self.currency()?,
                }))
            } else {
                Ok(Value::Number(n))
            };
        }
        match self.next()? {
            T::String(s) => Ok(Value::String(s)),
            T::Date(d) => Ok(Value::Date(d)),
            T::Tag(s) => Ok(Value::Tag(s)),
            T::Word(s) if s == "TRUE" => Ok(Value::Bool(true)),
            T::Word(s) if s == "FALSE" => Ok(Value::Bool(false)),
            T::Word(s) if s == "NULL" || s == "None" => Ok(Value::Null),
            T::Word(s) if valid_account(&s) => Ok(Value::Account(s)),
            T::Word(s) if valid_currency(&s) => Ok(Value::Currency(s)),
            _ => Err("Invalid metadata/custom value".into()),
        }
    }
    fn cost(&mut self) -> Result<CostSpec> {
        self.expect_symbol('{')?;
        let total_form = self.symbol('{');
        let mut cost = CostSpec::default();
        let mut amount_seen = false;
        while self.peek().is_some() && self.peek() != Some(&T::Symbol('}')) {
            match self.peek() {
                Some(T::Date(d)) => {
                    if cost.date.replace(*d).is_some() {
                        return Err("Duplicate cost date".into());
                    }
                    self.pos += 1;
                }
                Some(T::String(_)) => {
                    let s = self.string()?;
                    if cost.label.replace(s).is_some() {
                        return Err("Duplicate cost label".into());
                    }
                }
                Some(T::Symbol('*')) => {
                    if cost.merge {
                        return Err("Duplicate lot merge marker".into());
                    }
                    cost.merge = true;
                    self.pos += 1;
                }
                _ => {
                    if amount_seen {
                        return Err("Duplicate cost amount".into());
                    }
                    amount_seen = true;
                    let a = self.amount_spec()?;
                    if total_form {
                        cost.total = a.number;
                    } else {
                        cost.per = a.number;
                    }
                    cost.currency = a.currency;
                    if self.symbol('#') {
                        if total_form {
                            return Err("Compound cost inside total-cost braces".into());
                        }
                        let b = self.amount_spec()?;
                        cost.total = b.number;
                        if b.currency.is_some() {
                            if cost.currency.is_some() {
                                return Err("Duplicate cost currency".into());
                            }
                            cost.currency = b.currency;
                        }
                    }
                }
            }
            if self.peek() != Some(&T::Symbol('}')) {
                self.expect_symbol(',')?;
            }
        }
        self.expect_symbol('}')?;
        if total_form {
            self.expect_symbol('}')?;
        }
        Ok(cost)
    }
    fn decorations(
        &mut self,
        tags: &mut BTreeSet<String>,
        links: &mut BTreeSet<String>,
    ) -> Result<()> {
        while let Some(t) = self.peek() {
            match t {
                T::Tag(s) => {
                    tags.insert(s.clone());
                }
                T::Link(s) => {
                    links.insert(s.clone());
                }
                _ => return Err("Expected a tag or link".into()),
            }
            self.pos += 1;
        }
        Ok(())
    }
}

pub fn valid_account(s: &str) -> bool {
    let parts: Vec<_> = s.split(':').collect();
    parts.len() > 1
        && parts.iter().all(|p| {
            p.chars()
                .next()
                .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
                && p.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}
pub fn valid_currency(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 24
        && s.as_bytes()[0].is_ascii_uppercase()
        && s.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || "'._-".contains(c))
}
fn meta_key(s: &str) -> Option<&str> {
    let key = s.strip_suffix(':')?;
    (key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    .then_some(key)
}
fn flag(t: T) -> Result<String> {
    match t {
        T::Symbol(c) if "*!&#?%".contains(c) => Ok(c.to_string()),
        T::Word(s) if s.len() == 1 && s.chars().all(|c| c.is_ascii_uppercase()) => Ok(s),
        _ => Err("Invalid transaction/posting flag".into()),
    }
}

fn directive(
    c: &mut Cursor<'_>,
    tags: &mut BTreeSet<String>,
    links: &mut BTreeSet<String>,
) -> Result<Directive> {
    let t = c.next()?;
    let kind = match &t {
        T::Word(s) => s.as_str(),
        _ => "",
    };
    let d = match kind {
        "open" => {
            let account = c.account()?;
            let mut currencies = vec![];
            if matches!(c.peek(),Some(T::Word(s)) if valid_currency(s)) {
                currencies.push(c.currency()?);
                while c.symbol(',') {
                    currencies.push(c.currency()?);
                }
            }
            let booking = if matches!(c.peek(), Some(T::String(_))) {
                Some(c.string()?)
            } else {
                None
            };
            Directive::Open {
                account,
                currencies,
                booking,
            }
        }
        "close" => Directive::Close {
            account: c.account()?,
        },
        "commodity" => Directive::Commodity {
            currency: c.currency()?,
        },
        "balance" => {
            let account = c.account()?;
            let number = c.expression(0)?;
            let tolerance = if c.symbol('~') {
                Some(c.expression(0)?)
            } else {
                None
            };
            let currency = c.currency()?;
            Directive::Balance {
                account,
                amount: Amount { number, currency },
                tolerance,
            }
        }
        "pad" => Directive::Pad {
            account: c.account()?,
            source_account: c.account()?,
        },
        "note" => Directive::Note {
            account: c.account()?,
            comment: c.string()?,
        },
        "document" => Directive::Document {
            account: c.account()?,
            path: c.string()?,
        },
        "price" => Directive::Price {
            currency: c.currency()?,
            amount: c.amount()?,
        },
        "event" => Directive::Event {
            name: c.string()?,
            value: c.string()?,
        },
        "query" => Directive::Query {
            name: c.string()?,
            query: c.string()?,
        },
        "custom" => {
            let name = c.string()?;
            let mut values = vec![];
            while c.peek().is_some() {
                values.push(c.value()?);
            }
            Directive::Custom { name, values }
        }
        _ => {
            let flag = if kind == "txn" { "*".into() } else { flag(t)? };
            let mut strings = vec![];
            while matches!(c.peek(), Some(T::String(_))) {
                strings.push(c.string()?);
                if c.symbol('|') && strings.len() != 1 {
                    return Err("Unexpected payee separator".into());
                }
            }
            if strings.len() > 2 {
                return Err("A transaction accepts at most payee and narration".into());
            }
            let narration = strings.pop().unwrap_or_default();
            let payee = strings.pop();
            Directive::Transaction {
                flag,
                payee,
                narration,
                postings: vec![],
            }
        }
    };
    match d {
        Directive::Transaction { .. } | Directive::Note { .. } | Directive::Document { .. } => {
            c.decorations(tags, links)?
        }
        _ => c.done()?,
    };
    Ok(d)
}
fn posting(c: &mut Cursor<'_>, source: &Source) -> Result<Posting> {
    let flag = if !matches!(c.peek(),Some(T::Word(s)) if valid_account(s)) {
        Some(flag(c.next()?)?)
    } else {
        None
    };
    let account = c.account()?;
    let units = c.amount_spec()?;
    let cost = if c.peek() == Some(&T::Symbol('{')) {
        Some(c.cost()?)
    } else {
        None
    };
    let price = if c.symbol('@') {
        let total = c.symbol('@');
        Some(PriceSpec {
            amount: c.amount_spec()?,
            total,
        })
    } else {
        None
    };
    c.done()?;
    Ok(Posting {
        source: source.clone(),
        flag,
        account,
        units,
        cost,
        price,
        metadata: Metadata::new(),
        inferred: false,
    })
}
fn control(c: &mut Cursor<'_>) -> Result<Control> {
    let name = c.word()?;
    let r = match name.as_str() {
        "option" => Control::Option {
            name: c.string()?,
            value: c.string()?,
        },
        "include" => Control::Include {
            pattern: c.string()?,
        },
        "plugin" => Control::Plugin {
            module: c.string()?,
            config: if c.peek().is_some() {
                Some(c.string()?)
            } else {
                None
            },
        },
        "pushtag" | "poptag" => {
            let T::Tag(tag) = c.next()? else {
                return Err("Expected #tag".into());
            };
            if name == "pushtag" {
                Control::PushTag { tag }
            } else {
                Control::PopTag { tag }
            }
        }
        "pushmeta" | "popmeta" => {
            let raw = c.word()?;
            let key = meta_key(&raw).ok_or("Expected metadata key:")?.to_owned();
            if name == "pushmeta" {
                let value = if c.peek().is_some() {
                    c.value()?
                } else {
                    Value::Null
                };
                Control::PushMeta { key, value }
            } else {
                Control::PopMeta { key }
            }
        }
        _ => return Err("Unknown control directive".into()),
    };
    c.done()?;
    Ok(r)
}

/// Parse one file. Tag and metadata stacks are local to this file.
pub fn parse(file: &str, text: &str) -> Parsed {
    let (lines, diagnostics) = lex::lex(file, text);
    let mut parsed = Parsed {
        diagnostics,
        ..Parsed::default()
    };
    let mut tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut metadata: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut current: Option<usize> = None;
    let mut explicit_metadata = BTreeSet::new();
    for line in lines {
        let mut c = Cursor::new(&line.tokens);
        let outcome = (|| -> Result<()> {
            if line.indented {
                let entry = current
                    .and_then(|i| parsed.entries.get_mut(i))
                    .ok_or("Indented content has no directive")?;
                if let Some(T::Word(s)) = c.peek()
                    && let Some(key) = meta_key(s)
                {
                    let key = key.to_owned();
                    c.pos += 1;
                    let value = if c.peek().is_some() {
                        c.value()?
                    } else {
                        Value::Null
                    };
                    c.done()?;
                    let posting_index = match &entry.directive {
                        Directive::Transaction { postings, .. } => postings.len().checked_sub(1),
                        _ => None,
                    };
                    let target = match &mut entry.directive {
                        Directive::Transaction { postings, .. } if !postings.is_empty() => {
                            &mut postings.last_mut().expect("nonempty").metadata
                        }
                        _ => &mut entry.metadata,
                    };
                    // An explicit value overrides an inherited stack value; repeated explicit values are diagnosed below.
                    if !explicit_metadata.insert((current, posting_index, key.clone())) {
                        parsed.diagnostics.push(Diagnostic::warning(
                            "syntax.duplicate_metadata",
                            "Repeated metadata key; first value retained",
                            &line.source,
                        ));
                    } else {
                        target.insert(key, value);
                    }
                } else if matches!(c.peek(), Some(T::Tag(_) | T::Link(_))) {
                    c.decorations(&mut entry.tags, &mut entry.links)?;
                } else if let Directive::Transaction { postings, .. } = &mut entry.directive {
                    postings.push(posting(&mut c, &line.source)?);
                } else {
                    return Err("Only transactions may contain postings".into());
                }
            } else if let Some(T::Date(d)) = c.peek() {
                let date = *d;
                c.pos += 1;
                current = None;
                let mut entry_tags = tags.keys().cloned().collect();
                let mut links = BTreeSet::new();
                let directive = directive(&mut c, &mut entry_tags, &mut links)?;
                let entry = Entry {
                    id: format!("{}:{}", file, line.source.line),
                    source: line.source.clone(),
                    date,
                    metadata: metadata
                        .iter()
                        .filter_map(|(k, v)| v.last().map(|v| (k.clone(), v.clone())))
                        .collect(),
                    tags: entry_tags,
                    links,
                    generated: false,
                    directive,
                };
                current = Some(parsed.entries.len());
                parsed.entries.push(entry);
            } else if matches!(c.peek(),Some(T::Word(s)) if ["option","include","plugin","pushtag","poptag","pushmeta","popmeta"].contains(&s.as_str()))
            {
                current = None;
                let control = control(&mut c)?;
                match &control {
                    Control::PushTag { tag } => {
                        *tags.entry(tag.clone()).or_default() += 1;
                    }
                    Control::PopTag { tag } => {
                        let count = tags.get_mut(tag).ok_or("poptag without matching pushtag")?;
                        *count -= 1;
                        if *count == 0 {
                            tags.remove(tag);
                        }
                    }
                    Control::PushMeta { key, value } => {
                        metadata.entry(key.clone()).or_default().push(value.clone());
                    }
                    Control::PopMeta { key } => {
                        let stack = metadata
                            .get_mut(key)
                            .ok_or("popmeta without matching pushmeta")?;
                        stack.pop();
                        if stack.is_empty() {
                            metadata.remove(key);
                        }
                    }
                    _ => {}
                }
                parsed.configuration.push(Configuration {
                    source: line.source.clone(),
                    control,
                });
            } else if matches!(c.peek(), Some(T::Number(_))) {
                current = None;
                return Err("Invalid date or dated directive".into());
            } else {
                current = None;
            } // Prose/org headings are part of the text format.
            Ok(())
        })();
        if let Err(message) = outcome {
            let column = c
                .tokens
                .get(c.pos.saturating_sub(1))
                .map_or(1, |t| t.column);
            parsed.diagnostics.push(Diagnostic::error(
                "syntax.invalid",
                message,
                &Source {
                    column,
                    ..line.source
                },
            ));
        }
    }
    if !tags.is_empty() || !metadata.is_empty() {
        parsed.diagnostics.push(Diagnostic::warning(
            "syntax.unclosed_stack",
            "Tag or metadata stack is still active at end of file",
            &Source::new(file, text.lines().count().max(1), 1),
        ));
    }
    parsed
}
