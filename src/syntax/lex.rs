use crate::model::{Decimal, Diagnostic, Source};
use chrono::NaiveDate;
use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Word(String),
    String(String),
    Number(Decimal),
    Date(NaiveDate),
    Tag(String),
    Link(String),
    Symbol(char),
}
#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub column: usize,
}
#[derive(Debug)]
pub struct Line {
    pub source: Source,
    pub indented: bool,
    pub tokens: Vec<Token>,
}

pub fn date(s: &str) -> Option<NaiveDate> {
    if s.len() != 10 {
        return None;
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(s, "%Y/%m/%d"))
        .ok()
}

pub fn lex(file: &str, input: &str) -> (Vec<Line>, Vec<Diagnostic>) {
    let chars: Vec<char> = input.trim_start_matches('\u{feff}').chars().collect();
    let (mut i, mut row, mut col) = (0, 1, 1);
    let mut lines = Vec::new();
    let mut diagnostics = Vec::new();
    let mut tokens = Vec::new();
    let mut source = Source::new(file, 1, 1);
    let mut indented = false;
    let mut braces = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            if !tokens.is_empty() {
                lines.push(Line {
                    source: source.clone(),
                    indented,
                    tokens: std::mem::take(&mut tokens),
                });
            }
            i += 1;
            row += 1;
            col = 1;
            source.line = row;
            indented = false;
            continue;
        }
        if c.is_whitespace() {
            if col == 1 {
                indented = true;
            }
            i += 1;
            col += 1;
            continue;
        }
        if c == ';' || (tokens.is_empty() && (!indented && (c == '*' || c == '#' || c == '%'))) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
                col += 1;
            }
            continue;
        }
        let start_col = col;
        let kind = if c == '"' {
            i += 1;
            col += 1;
            let mut value = String::new();
            let mut ended = false;
            while i < chars.len() {
                let x = chars[i];
                i += 1;
                col += 1;
                if x == '"' {
                    ended = true;
                    break;
                }
                if x == '\\' && i < chars.len() {
                    let escape = chars[i];
                    i += 1;
                    col += 1;
                    value.push(match escape {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        other => other,
                    });
                } else {
                    value.push(x);
                    if x == '\n' {
                        row += 1;
                        col = 1;
                    }
                }
            }
            if !ended {
                diagnostics.push(Diagnostic::error(
                    "syntax.unterminated_string",
                    "Unterminated quoted string",
                    &Source::new(file, source.line, start_col),
                ));
            }
            TokenKind::String(value)
        } else if ((c == '#' && braces == 0) || c == '^')
            && chars
                .get(i + 1)
                .is_some_and(|x| x.is_alphanumeric() || *x == '_' || *x == '-')
        {
            i += 1;
            col += 1;
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || "_-./".contains(chars[i])) {
                i += 1;
                col += 1;
            }
            let value = chars[start..i].iter().collect();
            if c == '#' {
                TokenKind::Tag(value)
            } else {
                TokenKind::Link(value)
            }
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let maybe_date: String = chars[i..chars.len().min(i + 10)].iter().collect();
            if let Some(d) =
                date(&maybe_date).filter(|_| chars.get(i + 10).is_none_or(|c| !c.is_alphanumeric()))
            {
                i += 10;
                col += 10;
                TokenKind::Date(d)
            } else {
                let start = i;
                let mut dot = false;
                while i < chars.len() {
                    let x = chars[i];
                    if x.is_ascii_digit() {
                        i += 1;
                        col += 1;
                    } else if x == '.' && !dot {
                        dot = true;
                        i += 1;
                        col += 1;
                    } else if x == ',' && !dot && chars.get(i + 1).is_some_and(char::is_ascii_digit)
                    {
                        i += 1;
                        col += 1;
                    } else {
                        break;
                    }
                }
                let raw: String = chars[start..i].iter().collect();
                let number = raw.replace(',', "");
                let groups: Vec<_> = raw.split('.').next().unwrap_or("").split(',').collect();
                let bad_groups = groups.len() > 1
                    && (groups[0].is_empty()
                        || groups[0].len() > 3
                        || groups[1..].iter().any(|s| s.len() != 3));
                if number.len() > 4096 || bad_groups {
                    diagnostics.push(Diagnostic::error(
                        "syntax.number",
                        "Invalid thousands grouping or number exceeds 4096 digits",
                        &Source::new(file, row, start_col),
                    ));
                    TokenKind::Word(raw)
                } else {
                    match Decimal::from_str(&number) {
                        Ok(n) => TokenKind::Number(n),
                        Err(_) => {
                            diagnostics.push(Diagnostic::error(
                                "syntax.number",
                                "Invalid decimal number",
                                &Source::new(file, row, start_col),
                            ));
                            TokenKind::Word(raw)
                        }
                    }
                }
            }
        } else if "{}@,~()+-*/#?!|&%".contains(c) {
            i += 1;
            col += 1;
            TokenKind::Symbol(c)
        } else {
            let start = i;
            while i < chars.len()
                && !chars[i].is_whitespace()
                && !";\"{}@,~()+*/#^?!|&".contains(chars[i])
            {
                i += 1;
                col += 1;
            }
            if start == i {
                i += 1;
                col += 1;
            }
            TokenKind::Word(chars[start..i].iter().collect())
        };
        if kind == TokenKind::Symbol('{') {
            braces += 1;
        }
        if kind == TokenKind::Symbol('}') {
            braces = braces.saturating_sub(1);
        }
        tokens.push(Token {
            kind,
            column: start_col,
        });
    }
    if !tokens.is_empty() {
        lines.push(Line {
            source,
            indented,
            tokens,
        });
    }
    (lines, diagnostics)
}
