use crate::model::{Decimal, Diagnostic, SharedStr, Source};
use chrono::NaiveDate;
use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind<'a> {
    Word(&'a str),
    String(Cow<'a, str>),
    Number(Decimal),
    Date(NaiveDate),
    Tag(&'a str),
    Link(&'a str),
    Symbol(char),
}

#[derive(Debug, Clone)]
pub struct Token<'a> {
    pub kind: TokenKind<'a>,
    pub column: u32,
}

#[inline]
pub fn date(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    if b.len() != 10 {
        return None;
    }
    parse_date_bytes(b)
}

#[inline]
fn parse_date_bytes(b: &[u8]) -> Option<NaiveDate> {
    let sep = b[4];
    if (sep != b'-' && sep != b'/') || b[7] != sep {
        return None;
    }
    let d = |i: usize| -> Option<u32> {
        let c = b[i];
        c.is_ascii_digit().then(|| (c - b'0') as u32)
    };
    let year = (d(0)? * 1000 + d(1)? * 100 + d(2)? * 10 + d(3)?) as i32;
    let month = d(5)? * 10 + d(6)?;
    let day = d(8)? * 10 + d(9)?;
    NaiveDate::from_ymd_opt(year, month, day)
}

#[inline]
fn is_symbol_byte(b: u8) -> bool {
    matches!(
        b,
        b'{' | b'}'
            | b'@'
            | b','
            | b'~'
            | b'('
            | b')'
            | b'+'
            | b'-'
            | b'*'
            | b'/'
            | b'#'
            | b'?'
            | b'!'
            | b'|'
            | b'&'
            | b'%'
    )
}

#[inline]
fn is_word_stop_byte(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t'
            | b'\r'
            | b'\n'
            | 0x0b
            | 0x0c
            | b';'
            | b'"'
            | b'{'
            | b'}'
            | b'@'
            | b','
            | b'~'
            | b'('
            | b')'
            | b'+'
            | b'*'
            | b'/'
            | b'#'
            | b'^'
            | b'?'
            | b'!'
            | b'|'
            | b'&'
    )
}

#[inline]
fn is_tag_start_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

#[inline]
fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')
}

/// Stream non-empty logical lines directly from UTF-8 `&str` without allocating
/// `Vec<char>` or per-line `Vec<Token>` buffers.
pub fn lex_lines<'a>(
    file: &SharedStr,
    input: &'a str,
    diagnostics: &mut Vec<Diagnostic>,
    mut on_line: impl FnMut(u32, bool, &mut Vec<Token<'a>>, &mut Vec<Diagnostic>),
) {
    let text = input.trim_start_matches('\u{feff}');
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut row = 1u32;
    let mut col = 1u32;
    let mut line_row = 1u32;
    let mut indented = false;
    let mut braces = 0usize;
    let mut tokens: Vec<Token<'a>> = Vec::with_capacity(16);

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            if !tokens.is_empty() {
                on_line(line_row, indented, &mut tokens, diagnostics);
                tokens.clear();
            }
            i += 1;
            row = row.saturating_add(1);
            col = 1;
            line_row = row;
            indented = false;
            continue;
        }
        if b == b' ' || b == b'\t' || b == b'\r' || b == 0x0b || b == 0x0c {
            if col == 1 {
                indented = true;
            }
            i += 1;
            col = col.saturating_add(1);
            continue;
        }
        if b >= 0x80 {
            let ch = text[i..].chars().next().expect("valid utf8");
            if ch.is_whitespace() {
                if col == 1 {
                    indented = true;
                }
                i += ch.len_utf8();
                col = col.saturating_add(1);
                continue;
            }
        }
        if b == b';' || (tokens.is_empty() && !indented && matches!(b, b'*' | b'#' | b'%')) {
            while i < len && bytes[i] != b'\n' {
                if bytes[i] < 0x80 {
                    i += 1;
                    col = col.saturating_add(1);
                } else {
                    let ch = text[i..].chars().next().expect("valid utf8");
                    i += ch.len_utf8();
                    col = col.saturating_add(1);
                }
            }
            continue;
        }

        let start_col = col;
        let kind = if b == b'"' {
            i += 1;
            col = col.saturating_add(1);
            let content_start = i;
            let mut has_escape = false;
            let mut ended = false;
            let mut value = String::new();
            while i < len {
                let xb = bytes[i];
                if xb == b'"' {
                    if !has_escape {
                        let slice = &text[content_start..i];
                        i += 1;
                        col = col.saturating_add(1);
                        ended = true;
                        tokens.push(Token {
                            kind: TokenKind::String(Cow::Borrowed(slice)),
                            column: start_col,
                        });
                        break;
                    }
                    i += 1;
                    col = col.saturating_add(1);
                    ended = true;
                    break;
                }
                if xb == b'\\' && i + 1 < len {
                    if !has_escape {
                        has_escape = true;
                        value.push_str(&text[content_start..i]);
                    }
                    i += 1;
                    col = col.saturating_add(1);
                    let esc = text[i..].chars().next().expect("valid utf8");
                    i += esc.len_utf8();
                    col = col.saturating_add(1);
                    value.push(match esc {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        other => other,
                    });
                } else if xb < 0x80 {
                    if has_escape {
                        value.push(xb as char);
                    }
                    i += 1;
                    if xb == b'\n' {
                        row = row.saturating_add(1);
                        col = 1;
                    } else {
                        col = col.saturating_add(1);
                    }
                } else {
                    let ch = text[i..].chars().next().expect("valid utf8");
                    if has_escape {
                        value.push(ch);
                    }
                    i += ch.len_utf8();
                    col = col.saturating_add(1);
                }
            }
            if ended && !has_escape {
                continue;
            }
            if !ended {
                if !has_escape {
                    value.push_str(&text[content_start..i]);
                }
                diagnostics.push(Diagnostic::error(
                    "syntax.unterminated_string",
                    "Unterminated quoted string",
                    &Source {
                        file: file.clone(),
                        line: line_row,
                        column: start_col,
                    },
                ));
            }
            TokenKind::String(Cow::Owned(value))
        } else if ((b == b'#' && braces == 0) || b == b'^')
            && i + 1 < len
            && text[i + 1..].chars().next().is_some_and(is_tag_start_char)
        {
            i += 1;
            col = col.saturating_add(1);
            let start = i;
            while i < len {
                let xb = bytes[i];
                if xb < 0x80 {
                    if xb.is_ascii_alphanumeric() || matches!(xb, b'_' | b'-' | b'.' | b'/') {
                        i += 1;
                        col = col.saturating_add(1);
                    } else {
                        break;
                    }
                } else {
                    let ch = text[i..].chars().next().expect("valid utf8");
                    if is_tag_char(ch) {
                        i += ch.len_utf8();
                        col = col.saturating_add(1);
                    } else {
                        break;
                    }
                }
            }
            let slice = &text[start..i];
            if b == b'#' {
                TokenKind::Tag(slice)
            } else {
                TokenKind::Link(slice)
            }
        } else if b.is_ascii_digit() || (b == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit())
        {
            let matched_date = if i + 10 <= len {
                parse_date_bytes(&bytes[i..i + 10]).filter(|_| {
                    i + 10 == len
                        || !text[i + 10..]
                            .chars()
                            .next()
                            .is_some_and(char::is_alphanumeric)
                })
            } else {
                None
            };
            if let Some(d) = matched_date {
                i += 10;
                col = col.saturating_add(10);
                TokenKind::Date(d)
            } else {
                let start = i;
                let mut dot = false;
                let mut comma_count = 0usize;
                while i < len {
                    let xb = bytes[i];
                    if xb.is_ascii_digit() {
                        i += 1;
                        col = col.saturating_add(1);
                    } else if xb == b'.' && !dot {
                        dot = true;
                        i += 1;
                        col = col.saturating_add(1);
                    } else if xb == b',' && !dot && i + 1 < len && bytes[i + 1].is_ascii_digit() {
                        comma_count += 1;
                        i += 1;
                        col = col.saturating_add(1);
                    } else {
                        break;
                    }
                }
                let raw = &text[start..i];
                let bad_groups = if comma_count > 0 {
                    let int_part = raw.split('.').next().unwrap_or("");
                    let mut groups = int_part.split(',');
                    let first = groups.next().unwrap_or("");
                    first.is_empty() || first.len() > 3 || groups.any(|g| g.len() != 3)
                } else {
                    false
                };
                if raw.len() - comma_count > 4096 || bad_groups {
                    diagnostics.push(Diagnostic::error(
                        "syntax.number",
                        "Invalid thousands grouping or number exceeds 4096 digits",
                        &Source {
                            file: file.clone(),
                            line: row,
                            column: start_col,
                        },
                    ));
                    TokenKind::Word(raw)
                } else {
                    match Decimal::parse_lexed_number(raw) {
                        Some(n) => TokenKind::Number(n),
                        None => {
                            diagnostics.push(Diagnostic::error(
                                "syntax.number",
                                "Invalid decimal number",
                                &Source {
                                    file: file.clone(),
                                    line: row,
                                    column: start_col,
                                },
                            ));
                            TokenKind::Word(raw)
                        }
                    }
                }
            }
        } else if is_symbol_byte(b) {
            i += 1;
            col = col.saturating_add(1);
            if b == b'{' {
                braces += 1;
            } else if b == b'}' {
                braces = braces.saturating_sub(1);
            }
            TokenKind::Symbol(b as char)
        } else {
            let start = i;
            while i < len {
                let xb = bytes[i];
                if xb < 0x80 {
                    if is_word_stop_byte(xb) {
                        break;
                    }
                    i += 1;
                    col = col.saturating_add(1);
                } else {
                    let ch = text[i..].chars().next().expect("valid utf8");
                    if ch.is_whitespace() {
                        break;
                    }
                    i += ch.len_utf8();
                    col = col.saturating_add(1);
                }
            }
            if start == i {
                let ch = text[i..].chars().next().expect("valid utf8");
                i += ch.len_utf8();
                col = col.saturating_add(1);
            }
            TokenKind::Word(&text[start..i])
        };
        tokens.push(Token {
            kind,
            column: start_col,
        });
    }
    if !tokens.is_empty() {
        on_line(line_row, indented, &mut tokens, diagnostics);
    }
}
