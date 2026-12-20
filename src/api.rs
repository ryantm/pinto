use crate::{engine::in_account, model::*};
use chrono::NaiveDate;
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Deserialize, Serialize, Args)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    #[arg(long)]
    pub account: Option<String>,
    #[arg(long)]
    pub currency: Option<String>,
    #[arg(long)]
    pub tag: Option<String>,
    #[arg(long)]
    pub link: Option<String>,
    #[arg(long)]
    pub kind: Option<String>,
    #[arg(long)]
    pub from: Option<NaiveDate>,
    #[arg(long)]
    pub through: Option<NaiveDate>,
    #[arg(long)]
    pub search: Option<String>,
    #[arg(long)]
    pub offset: Option<usize>,
    #[arg(long)]
    pub limit: Option<usize>,
}
#[derive(Serialize)]
pub struct Page<'a> {
    pub schema_version: u32,
    pub revision: &'a str,
    pub valid: bool,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub next_offset: Option<usize>,
    pub entries: Vec<&'a Entry>,
}
impl Filter {
    pub fn validate(&self) -> Result<(), String> {
        if self.from.zip(self.through).is_some_and(|(a, b)| a > b) {
            return Err("from must not be after through".into());
        }
        if self.limit.is_some_and(|n| n == 0 || n > 1000) {
            return Err("limit must be between 1 and 1000".into());
        }
        if self.kind.as_ref().is_some_and(|k| {
            ![
                "open",
                "close",
                "commodity",
                "transaction",
                "balance",
                "pad",
                "note",
                "document",
                "price",
                "event",
                "query",
                "custom",
            ]
            .contains(&k.as_str())
        }) {
            return Err("Unknown entry kind".into());
        }
        Ok(())
    }
    fn matches(&self, e: &Entry, search_lower: Option<&str>) -> bool {
        if self
            .account
            .as_ref()
            .is_some_and(|a| !e.directive.any_account(|name| in_account(name, a)))
        {
            return false;
        }
        if self.from.is_some_and(|d| e.date < d) || self.through.is_some_and(|d| e.date > d) {
            return false;
        }
        if self.kind.as_ref().is_some_and(|k| k != e.directive.kind()) {
            return false;
        }
        if self
            .tag
            .as_ref()
            .is_some_and(|t| !e.tags.contains(t.trim_start_matches('#')))
        {
            return false;
        }
        if self
            .link
            .as_ref()
            .is_some_and(|l| !e.links.contains(l.trim_start_matches('^')))
        {
            return false;
        }
        if let Some(currency) = &self.currency {
            let cur = currency.as_str();
            let matched = match &e.directive {
                Directive::Transaction { postings, .. } => postings.iter().any(|p| {
                    p.units.currency.as_deref() == Some(cur)
                        || p.cost.as_deref().and_then(|c| c.currency.as_deref()) == Some(cur)
                        || p.price
                            .as_deref()
                            .and_then(|p| p.amount.currency.as_deref())
                            == Some(cur)
                }),
                Directive::Commodity { currency: c } => c == cur,
                Directive::Price {
                    currency: c,
                    amount,
                } => c == cur || amount.currency == cur,
                Directive::Balance { amount, .. } => amount.currency == cur,
                Directive::Open { currencies, .. } => currencies.iter().any(|c| c == cur),
                _ => false,
            };
            if !matched {
                return false;
            }
        }
        if let Some(text) = search_lower {
            let matched = e.directive.any_account(|a| a.to_lowercase().contains(text))
                || match &e.directive {
                    Directive::Transaction {
                        payee, narration, ..
                    } => {
                        payee
                            .as_deref()
                            .is_some_and(|p| p.to_lowercase().contains(text))
                            || narration.to_lowercase().contains(text)
                    }
                    Directive::Note { comment, .. } => comment.to_lowercase().contains(text),
                    Directive::Document { path, .. } => path.to_lowercase().contains(text),
                    Directive::Custom { name, .. }
                    | Directive::Event { name, .. }
                    | Directive::Query { name, .. } => name.to_lowercase().contains(text),
                    _ => false,
                };
            if !matched {
                return false;
            }
        }
        true
    }
}
pub fn entries<'a>(s: &'a Snapshot, filter: &Filter) -> Result<Page<'a>, String> {
    filter.validate()?;
    let offset = filter.offset.unwrap_or(0);
    let limit = filter.limit.unwrap_or(100);
    let search_lower = filter.search.as_ref().map(|t| t.to_lowercase());
    let mut total = 0usize;
    let mut entries = Vec::with_capacity(limit.min(s.entries.len()));
    for e in &s.entries {
        if filter.matches(e, search_lower.as_deref()) {
            if total >= offset && entries.len() < limit {
                entries.push(e);
            }
            total += 1;
        }
    }
    let next = offset.saturating_add(limit);
    Ok(Page {
        schema_version: 1,
        revision: &s.revision,
        valid: s.valid,
        total,
        offset,
        limit,
        next_offset: (next < total).then_some(next),
        entries,
    })
}
pub fn balances(s: &Snapshot, account: Option<&str>) -> Balances {
    s.balances
        .iter()
        .filter(|(a, _)| account.is_none_or(|p| in_account(a, p)))
        .map(|(a, b)| (a.clone(), b.clone()))
        .collect()
}
pub fn summary(s: &Snapshot) -> JsonValue {
    json!({"schema_version":1,"revision":s.revision,"valid":s.valid,
        "title":s.options.get("title").and_then(|v|v.last()).map_or("Pinto ledger",String::as_str),
        "files":s.files.len(),"entries":s.entries.len(),"accounts":s.accounts.len(),
        "transactions":s.entries.iter().filter(|e|matches!(e.directive,Directive::Transaction{..})).count(),
        "errors":s.error_count(),"warnings":s.diagnostics.len()-s.error_count(),
        "first_date":s.entries.first().map(|e|e.date),"last_date":s.entries.last().map(|e|e.date)})
}
/// Safe for the private-ledger development smoke test: no values or source paths.
pub fn aggregate_check(s: &Snapshot) -> JsonValue {
    let mut codes: BTreeMap<&str, usize> = BTreeMap::new();
    for d in &s.diagnostics {
        *codes.entry(d.code.as_str()).or_default() += 1;
    }
    json!({"valid":s.valid,"files":s.files.len(),"entries":s.entries.len(),"accounts":s.accounts.len(),"errors":s.error_count(),"warnings":s.diagnostics.len()-s.error_count(),"diagnostic_codes":codes})
}
pub fn capabilities() -> JsonValue {
    serde_json::from_str(include_str!("../docs/agent-schema.json")).expect("embedded valid schema")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: JsonValue,
    pub method: String,
    #[serde(default = "empty_params")]
    pub params: JsonValue,
}
fn empty_params() -> JsonValue {
    json!({})
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountParams {
    account: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextParams {
    text: String,
}
fn serialize(value: impl Serialize) -> Result<JsonValue, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct OkEnvelope<'a, T: Serialize> {
    schema_version: u32,
    id: &'a JsonValue,
    ok: bool,
    result: T,
}

#[derive(Serialize)]
struct ErrBody<'a> {
    code: &'a str,
    message: &'a str,
}

#[derive(Serialize)]
struct ErrEnvelope<'a> {
    schema_version: u32,
    id: &'a JsonValue,
    ok: bool,
    error: ErrBody<'a>,
}

fn write_ok(
    out: &mut impl std::io::Write,
    id: &JsonValue,
    result: impl Serialize,
) -> std::io::Result<()> {
    serde_json::to_writer(
        out,
        &OkEnvelope {
            schema_version: 1,
            id,
            ok: true,
            result,
        },
    )
    .map_err(std::io::Error::other)
}

fn write_err(out: &mut impl std::io::Write, id: &JsonValue, message: &str) -> std::io::Result<()> {
    serde_json::to_writer(
        out,
        &ErrEnvelope {
            schema_version: 1,
            id,
            ok: false,
            error: ErrBody {
                code: "request.invalid",
                message,
            },
        },
    )
    .map_err(std::io::Error::other)
}

/// Stream a JSON-line agent response directly to `out` without building an
/// intermediate `serde_json::Value` DOM for large results.
pub fn write_response(
    snapshot: &Snapshot,
    request: Request,
    out: &mut impl std::io::Write,
) -> std::io::Result<()> {
    let id = &request.id;
    let params_empty = matches!(&request.params, JsonValue::Object(map) if map.is_empty());
    match request.method.as_str() {
        "capabilities" | "summary" | "snapshot" | "diagnostics" | "accounts" => {
            if !params_empty {
                return write_err(out, id, "This method accepts no parameters");
            }
            match request.method.as_str() {
                "capabilities" => write_ok(out, id, capabilities()),
                "summary" => write_ok(out, id, summary(snapshot)),
                "snapshot" => write_ok(out, id, snapshot),
                "diagnostics" => write_ok(out, id, &snapshot.diagnostics),
                _ => write_ok(out, id, &snapshot.accounts),
            }
        }
        "entries" => match serde_json::from_value::<Filter>(request.params) {
            Ok(filter) => match entries(snapshot, &filter) {
                Ok(page) => write_ok(out, id, page),
                Err(msg) => write_err(out, id, &msg),
            },
            Err(e) => write_err(out, id, &e.to_string()),
        },
        "balances" => match serde_json::from_value::<AccountParams>(request.params) {
            Ok(params) => write_ok(out, id, balances(snapshot, params.account.as_deref())),
            Err(e) => write_err(out, id, &e.to_string()),
        },
        "reports" => match serde_json::from_value::<crate::reports::Query>(request.params) {
            Ok(query) => match crate::reports::build(snapshot, query) {
                Ok(report) => write_ok(out, id, report),
                Err(msg) => write_err(out, id, &msg),
            },
            Err(e) => write_err(out, id, &e.to_string()),
        },
        "validate" => match serde_json::from_value::<TextParams>(request.params) {
            Ok(params) => {
                if params.text.len() > 1024 * 1024 {
                    write_err(out, id, "text exceeds 1 MiB")
                } else {
                    write_ok(out, id, crate::loader::from_text(&params.text))
                }
            }
            Err(e) => write_err(out, id, &e.to_string()),
        },
        other => write_err(out, id, &format!("Unknown method '{other}'")),
    }
}

pub fn dispatch(snapshot: &Snapshot, request: Request) -> JsonValue {
    let result: Result<JsonValue, String> = (|| match request.method.as_str() {
        "capabilities" | "summary" | "snapshot" | "diagnostics" | "accounts" => {
            if request.params != json!({}) {
                return Err("This method accepts no parameters".into());
            }
            match request.method.as_str() {
                "capabilities" => Ok(capabilities()),
                "summary" => Ok(summary(snapshot)),
                "snapshot" => serialize(snapshot),
                "diagnostics" => serialize(&snapshot.diagnostics),
                _ => serialize(&snapshot.accounts),
            }
        }
        "entries" => {
            let filter: Filter =
                serde_json::from_value(request.params).map_err(|e| e.to_string())?;
            serialize(entries(snapshot, &filter)?)
        }
        "balances" => {
            let params: AccountParams =
                serde_json::from_value(request.params).map_err(|e| e.to_string())?;
            serialize(balances(snapshot, params.account.as_deref()))
        }
        "reports" => {
            let query: crate::reports::Query =
                serde_json::from_value(request.params).map_err(|e| e.to_string())?;
            serialize(crate::reports::build(snapshot, query)?)
        }
        "validate" => {
            let params: TextParams =
                serde_json::from_value(request.params).map_err(|e| e.to_string())?;
            if params.text.len() > 1024 * 1024 {
                return Err("text exceeds 1 MiB".into());
            }
            serialize(crate::loader::from_text(&params.text))
        }
        _ => Err(format!("Unknown method '{}'", request.method)),
    })();
    match result {
        Ok(value) => json!({"schema_version":1,"id":request.id,"ok":true,"result":value}),
        Err(message) => {
            json!({"schema_version":1,"id":request.id,"ok":false,"error":{"code":"request.invalid","message":message}})
        }
    }
}
