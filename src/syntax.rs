mod lex;
use crate::model::*;
use lex::{Token, TokenKind as T};
use std::collections::BTreeMap;

pub use lex::date;

type Result<T> = std::result::Result<T, String>;

struct Cursor<'a, 't> {
    tokens: &'t [Token<'a>],
    pos: usize,
    depth: usize,
    intern: &'t mut Interner,
}

impl<'a, 't> Cursor<'a, 't> {
    fn new(tokens: &'t [Token<'a>], intern: &'t mut Interner) -> Self {
        Self {
            tokens,
            pos: 0,
            depth: 0,
            intern,
        }
    }
    #[inline]
    fn peek(&self) -> Option<&TokenKindRef<'a>> {
        self.tokens.get(self.pos).map(|t| &t.kind)
    }
    #[inline]
    fn next_token(&mut self) -> Result<&'t TokenKindRef<'a>> {
        let t = self
            .tokens
            .get(self.pos)
            .map(|t| &t.kind)
            .ok_or("Unexpected end of line")?;
        self.pos += 1;
        Ok(t)
    }
    #[inline]
    fn symbol(&mut self, s: char) -> bool {
        if self.peek() == Some(&T::Symbol(s)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    #[inline]
    fn expect_symbol(&mut self, s: char) -> Result<()> {
        if self.symbol(s) {
            Ok(())
        } else {
            Err(format!("Expected '{s}'"))
        }
    }
    #[inline]
    fn done(&self) -> Result<()> {
        if self.pos == self.tokens.len() {
            Ok(())
        } else {
            Err("Unexpected trailing input".into())
        }
    }
    fn string_str(&mut self) -> Result<&'t str> {
        match self.next_token()? {
            T::String(s) => Ok(s.as_ref()),
            _ => Err("Expected a quoted string".into()),
        }
    }
    fn string_box(&mut self) -> Result<Box<str>> {
        Ok(Box::from(self.string_str()?))
    }
    fn string_shared(&mut self) -> Result<SharedStr> {
        Ok(SharedStr::from(self.string_str()?))
    }
    fn word_str(&mut self) -> Result<&'a str> {
        match self.next_token()? {
            T::Word(s) => Ok(*s),
            _ => Err("Expected an identifier".into()),
        }
    }
    fn account(&mut self) -> Result<SharedStr> {
        let s = self.word_str()?;
        if valid_account(s) {
            Ok(self.intern.intern(s))
        } else {
            Err("Invalid account name".into())
        }
    }
    fn currency(&mut self) -> Result<SharedStr> {
        let s = self.word_str()?;
        if valid_currency(s) {
            Ok(self.intern.intern(s))
        } else {
            Err("Invalid currency symbol".into())
        }
    }
    #[inline]
    fn is_number(&self) -> bool {
        matches!(self.peek(), Some(T::Number(_) | T::Symbol('+' | '-' | '(')))
    }
    fn expression(&mut self, min: u8) -> Result<Decimal> {
        self.depth += 1;
        if self.depth > 128 {
            return Err("Expression nesting exceeds 128".into());
        }
        let mut left = match self.next_token()? {
            T::Number(n) => n.clone(),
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
        let currency = if matches!(self.peek(), Some(T::Word(s)) if valid_currency(s)) {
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
            return if matches!(self.peek(), Some(T::Word(s)) if valid_currency(s) && *s != "TRUE" && *s != "FALSE" && *s != "NULL")
            {
                Ok(Value::Amount(Amount {
                    number: n,
                    currency: self.currency()?,
                }))
            } else {
                Ok(Value::Number(n))
            };
        }
        match self.next_token()? {
            T::String(s) => Ok(Value::String(SharedStr::from(s.as_ref()))),
            T::Date(d) => Ok(Value::Date(*d)),
            T::Tag(s) => Ok(Value::Tag(self.intern.intern(s))),
            T::Word(s) if *s == "TRUE" => Ok(Value::Bool(true)),
            T::Word(s) if *s == "FALSE" => Ok(Value::Bool(false)),
            T::Word(s) if *s == "NULL" || *s == "None" => Ok(Value::Null),
            T::Word(s) if valid_account(s) => Ok(Value::Account(self.intern.intern(s))),
            T::Word(s) if valid_currency(s) => Ok(Value::Currency(self.intern.intern(s))),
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
                    let s = self.string_shared()?;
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
    fn decorations(&mut self, tags: &mut TagSet, links: &mut TagSet) -> Result<()> {
        while let Some(t) = self.peek() {
            match *t {
                T::Tag(s) => {
                    tags.insert(self.intern.intern(s));
                }
                T::Link(s) => {
                    links.insert(self.intern.intern(s));
                }
                _ => return Err("Expected a tag or link".into()),
            }
            self.pos += 1;
        }
        Ok(())
    }
}

type TokenKindRef<'a> = lex::TokenKind<'a>;

#[inline]
pub fn valid_account(s: &str) -> bool {
    let mut parts = 0usize;
    for p in s.split(':') {
        let mut chars = p.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(first.is_uppercase() || first.is_ascii_digit()) {
            return false;
        }
        if !chars.all(|c| c.is_alphanumeric() || c == '-') {
            return false;
        }
        parts += 1;
    }
    parts > 1
}

#[inline]
pub fn valid_currency(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 24
        && b[0].is_ascii_uppercase()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter().all(|&c| {
            c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, b'\'' | b'.' | b'_' | b'-')
        })
}

#[inline]
fn meta_key(s: &str) -> Option<&str> {
    let key = s.strip_suffix(':')?;
    let b = key.as_bytes();
    (!b.is_empty()
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
    .then_some(key)
}

fn flag_char(t: &TokenKindRef<'_>) -> Result<char> {
    match *t {
        T::Symbol(c) if matches!(c, '*' | '!' | '&' | '#' | '?' | '%') => Ok(c),
        T::Word(s) if s.len() == 1 && s.as_bytes()[0].is_ascii_uppercase() => {
            Ok(s.as_bytes()[0] as char)
        }
        _ => Err("Invalid transaction/posting flag".into()),
    }
}

fn flag(t: &TokenKindRef<'_>, intern: &mut Interner) -> Result<SharedStr> {
    let c = flag_char(t)?;
    let mut buf = [0u8; 4];
    Ok(intern.intern(c.encode_utf8(&mut buf)))
}

fn directive(c: &mut Cursor<'_, '_>, tags: &mut TagSet, links: &mut TagSet) -> Result<Directive> {
    let t = c.next_token()?;
    let kind = match *t {
        T::Word(s) => s,
        _ => "",
    };
    let d = match kind {
        "open" => {
            let account = c.account()?;
            let mut currencies = vec![];
            if matches!(c.peek(), Some(T::Word(s)) if valid_currency(s)) {
                currencies.push(c.currency()?);
                while c.symbol(',') {
                    currencies.push(c.currency()?);
                }
            }
            let booking = if matches!(c.peek(), Some(T::String(_))) {
                let s = c.string_str()?;
                Some(c.intern.intern(s))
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
                Some(Box::new(c.expression(0)?))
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
            comment: c.string_box()?,
        },
        "document" => Directive::Document {
            account: c.account()?,
            path: c.string_shared()?,
        },
        "price" => Directive::Price {
            currency: c.currency()?,
            amount: c.amount()?,
        },
        "event" => Directive::Event {
            name: c.string_box()?,
            value: c.string_box()?,
        },
        "query" => Directive::Query {
            name: c.string_box()?,
            query: c.string_box()?,
        },
        "custom" => {
            let name = c.string_box()?;
            let mut values = vec![];
            while c.peek().is_some() {
                values.push(c.value()?);
            }
            Directive::Custom { name, values }
        }
        _ => {
            let flag = if kind == "txn" {
                c.intern.intern("*")
            } else {
                flag(t, c.intern)?
            };
            let mut first: Option<&str> = None;
            let mut second: Option<&str> = None;
            let mut count = 0usize;
            while matches!(c.peek(), Some(T::String(_))) {
                let s = c.string_str()?;
                count += 1;
                if count == 1 {
                    first = Some(s);
                } else if count == 2 {
                    second = Some(s);
                }
                if c.symbol('|') && count != 1 {
                    return Err("Unexpected payee separator".into());
                }
            }
            if count > 2 {
                return Err("A transaction accepts at most payee and narration".into());
            }
            let (payee, narration) = match (first, second) {
                (Some(p), Some(n)) => (Some(c.intern.intern(p)), Box::<str>::from(n)),
                (Some(n), None) => (None, Box::<str>::from(n)),
                _ => (None, Box::from("")),
            };
            Directive::Transaction {
                flag,
                payee,
                narration,
                postings: Vec::with_capacity(2),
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

fn posting(c: &mut Cursor<'_, '_>, source: &Source) -> Result<Posting> {
    let flag = if !matches!(c.peek(), Some(T::Word(s)) if valid_account(s)) {
        let tok = c.next_token()?;
        Some(flag_char(tok)?)
    } else {
        None
    };
    let account = c.account()?;
    let units = c.amount_spec()?;
    let cost = if c.peek() == Some(&T::Symbol('{')) {
        Some(Box::new(c.cost()?))
    } else {
        None
    };
    let price = if c.symbol('@') {
        let total = c.symbol('@');
        Some(Box::new(PriceSpec {
            amount: c.amount_spec()?,
            total,
        }))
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

fn control(c: &mut Cursor<'_, '_>) -> Result<Control> {
    let name = c.word_str()?;
    let r = match name {
        "option" => Control::Option {
            name: c.string_shared()?,
            value: c.string_shared()?,
        },
        "include" => Control::Include {
            pattern: c.string_shared()?,
        },
        "plugin" => Control::Plugin {
            module: c.string_shared()?,
            config: if c.peek().is_some() {
                Some(c.string_shared()?)
            } else {
                None
            },
        },
        "pushtag" | "poptag" => {
            let T::Tag(tag) = *c.next_token()? else {
                return Err("Expected #tag".into());
            };
            let tag = c.intern.intern(tag);
            if name == "pushtag" {
                Control::PushTag { tag }
            } else {
                Control::PopTag { tag }
            }
        }
        "pushmeta" | "popmeta" => {
            let raw = c.word_str()?;
            let key_str = meta_key(raw).ok_or("Expected metadata key:")?;
            let key = c.intern.intern(key_str);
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

/// Parse one file with a pre-shared file path. Tag and metadata stacks are local to this file.
pub fn parse_shared(file: SharedStr, text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut intern = Interner::default();
    let mut tags: BTreeMap<SharedStr, usize> = BTreeMap::new();
    let mut metadata: BTreeMap<SharedStr, Vec<Value>> = BTreeMap::new();
    let mut current: Option<usize> = None;
    let mut explicit_metadata: Vec<(Option<usize>, SharedStr)> = Vec::new();
    let mut diagnostics = Vec::new();

    lex::lex_lines(
        &file,
        text,
        &mut diagnostics,
        |line_row, indented, tokens, diags| {
            let source = Source {
                file: file.clone(),
                line: line_row,
                column: 1,
            };
            let mut c = Cursor::new(tokens, &mut intern);
            let outcome = (|| -> Result<()> {
                if indented {
                    let entry = current
                        .and_then(|i| parsed.entries.get_mut(i))
                        .ok_or("Indented content has no directive")?;
                    if let Some(T::Word(s)) = c.peek()
                        && let Some(key) = meta_key(s)
                    {
                        let key = c.intern.intern(key);
                        c.pos += 1;
                        let value = if c.peek().is_some() {
                            c.value()?
                        } else {
                            Value::Null
                        };
                        c.done()?;
                        let posting_index = match &entry.directive {
                            Directive::Transaction { postings, .. } => {
                                postings.len().checked_sub(1)
                            }
                            _ => None,
                        };
                        let target = match &mut entry.directive {
                            Directive::Transaction { postings, .. } if !postings.is_empty() => {
                                &mut postings.last_mut().expect("nonempty").metadata
                            }
                            _ => &mut entry.metadata,
                        };
                        // An explicit value overrides an inherited stack value; repeated explicit values are diagnosed below.
                        if explicit_metadata
                            .iter()
                            .any(|(pi, k)| *pi == posting_index && k == &key)
                        {
                            diags.push(Diagnostic::warning(
                                "syntax.duplicate_metadata",
                                "Repeated metadata key; first value retained",
                                &source,
                            ));
                        } else {
                            explicit_metadata.push((posting_index, key.clone()));
                            target.insert(key, value);
                        }
                    } else if matches!(c.peek(), Some(T::Tag(_) | T::Link(_))) {
                        c.decorations(&mut entry.tags, &mut entry.links)?;
                    } else if let Directive::Transaction { postings, .. } = &mut entry.directive {
                        postings.push(posting(&mut c, &source)?);
                    } else {
                        return Err("Only transactions may contain postings".into());
                    }
                } else if let Some(T::Date(d)) = c.peek() {
                    let date = *d;
                    c.pos += 1;
                    current = None;
                    explicit_metadata.clear();
                    let mut entry_tags: TagSet = tags.keys().cloned().collect();
                    let mut links = TagSet::new();
                    let directive = directive(&mut c, &mut entry_tags, &mut links)?;
                    let entry_meta: Metadata = if metadata.is_empty() {
                        Metadata::new()
                    } else {
                        metadata
                            .iter()
                            .filter_map(|(k, v)| v.last().map(|v| (k.clone(), v.clone())))
                            .collect()
                    };
                    let entry = Entry {
                        id: EntryId::SourceLine {
                            file: file.clone(),
                            line: line_row,
                        },
                        source: source.clone(),
                        date,
                        metadata: entry_meta,
                        tags: entry_tags,
                        links,
                        generated: false,
                        directive,
                    };
                    current = Some(parsed.entries.len());
                    parsed.entries.push(entry);
                } else if matches!(
                    c.peek(),
                    Some(T::Word(
                        "option"
                            | "include"
                            | "plugin"
                            | "pushtag"
                            | "poptag"
                            | "pushmeta"
                            | "popmeta"
                    ))
                ) {
                    current = None;
                    explicit_metadata.clear();
                    let control = control(&mut c)?;
                    match &control {
                        Control::PushTag { tag } => {
                            *tags.entry(tag.clone()).or_default() += 1;
                        }
                        Control::PopTag { tag } => {
                            let count =
                                tags.get_mut(tag).ok_or("poptag without matching pushtag")?;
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
                        source: source.clone(),
                        control,
                    });
                } else if matches!(c.peek(), Some(T::Number(_))) {
                    current = None;
                    explicit_metadata.clear();
                    return Err("Invalid date or dated directive".into());
                } else {
                    current = None;
                    explicit_metadata.clear();
                } // Prose/org headings are part of the text format.
                Ok(())
            })();
            if let Err(message) = outcome {
                let column = c
                    .tokens
                    .get(c.pos.saturating_sub(1))
                    .map_or(1, |t| t.column);
                diags.push(Diagnostic::error(
                    "syntax.invalid",
                    message,
                    &Source { column, ..source },
                ));
            }
        },
    );
    parsed.diagnostics = diagnostics;
    if !tags.is_empty() || !metadata.is_empty() {
        parsed.diagnostics.push(Diagnostic::warning(
            "syntax.unclosed_stack",
            "Tag or metadata stack is still active at end of file",
            &Source::new(file, text.lines().count().max(1), 1),
        ));
    }
    parsed
}

/// Parse one file. Tag and metadata stacks are local to this file.
pub fn parse(file: &str, text: &str) -> Parsed {
    parse_shared(SharedStr::from(file), text)
}
