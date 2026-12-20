use crate::{api, engine, loader, model::Snapshot, reports};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, sync::watch};

const UPLOAD_LIMIT: usize = 20 * 1024 * 1024;
use topcoat::{
    context::{Cx, app_context},
    router::{
        Body, BodyLimit, Compression, CompressionLevel, HeaderValue, LayerFn, Next, OriginPolicy,
        Router, RouterService, StatusCode, TrailingSlash,
        content::{
            Html, Json,
            sse::{Event, KeepAlive, Sse},
        },
        request::{self, Bytes, FromRequest},
        response::{IntoResponse, Response},
        route,
    },
};

#[derive(Clone)]
pub struct AppState {
    pub ledger: watch::Sender<Arc<Snapshot>>,
    allowed_hosts: Vec<String>,
    upload_dir: Option<PathBuf>,
    cache: Arc<Mutex<(loader::Cache, engine::EvalCache)>>,
}
impl AppState {
    pub fn new(snapshot: Snapshot) -> Self {
        let (ledger, _) = watch::channel(Arc::new(snapshot));
        Self {
            ledger,
            upload_dir: None,
            allowed_hosts: vec!["localhost".into(), "127.0.0.1".into(), "::1".into()],
            cache: Arc::new(Mutex::new((
                loader::Cache::default(),
                engine::EvalCache::default(),
            ))),
        }
    }
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.ledger.borrow().clone()
    }
    pub fn set_upload_dir(&mut self, directory: PathBuf) -> std::io::Result<()> {
        let directory = directory.canonicalize()?;
        if !directory.is_dir() {
            return Err(std::io::Error::other(
                "Upload destination must be a directory",
            ));
        }
        self.upload_dir = Some(directory);
        Ok(())
    }
    pub fn allow_host(&mut self, hostname: String) {
        self.allowed_hosts.push(hostname);
    }
}
fn error(
    cx: &Cx,
    status: StatusCode,
    code: &str,
    message: impl Into<String>,
) -> topcoat::Result<Response> {
    (
        status,
        Json(json!({"schema_version":1,"error":{"code":code,"message":message.into()}})),
    )
        .into_response(cx)
}
/// Parse and validate an HTTP `Host` header value (RFC 3986 `host [ ":" port ]`),
/// returning the bare hostname (without IPv6 brackets or port) only when well-formed.
pub fn extract_valid_hostname(host: &str) -> Option<&str> {
    if host.is_empty()
        || host
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    if let Some(after_open) = host.strip_prefix('[') {
        let close = after_open.find(']')?;
        let inner = &after_open[..close];
        let rest = &after_open[close + 1..];
        if inner.is_empty() || inner.contains(['[', ']', '@', '/']) {
            return None;
        }
        if let Some(port) = rest.strip_prefix(':') {
            if port.is_empty()
                || !port.bytes().all(|b| b.is_ascii_digit())
                || port.parse::<u16>().is_err()
            {
                return None;
            }
        } else if !rest.is_empty() {
            return None;
        }
        return Some(inner);
    }
    if host.contains(['[', ']', '@', '/']) {
        return None;
    }
    if let Some((name, port)) = host.split_once(':') {
        if name.is_empty()
            || port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().is_err()
        {
            return None;
        }
        Some(name)
    } else {
        Some(host)
    }
}

/// Pure Host & Origin allowlist validator (OPT-7 verification target).
/// Returns `None` if allowed, or `Some((error_code, message))` if rejected.
pub fn validate_host_origin(
    allowed_hosts: &[String],
    host: &str,
    origin: Option<&str>,
) -> Option<(&'static str, &'static str)> {
    let Some(hostname) = extract_valid_hostname(host) else {
        return Some(("http.host", "Unrecognized Host header"));
    };
    if !allowed_hosts
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(hostname))
    {
        return Some(("http.host", "Unrecognized Host header"));
    }
    if let Some(origin) = origin {
        let matches_http = origin
            .strip_prefix("http://")
            .is_some_and(|rest| rest == host);
        let matches_https = origin
            .strip_prefix("https://")
            .is_some_and(|rest| rest == host);
        if !matches_http && !matches_https {
            return Some(("http.origin", "Cross-origin requests are disabled"));
        }
    }
    None
}

/// Pure upload filename confinement validator (OPT-7 verification target).
pub fn is_valid_upload_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

fn check_origin(cx: &Cx) -> Option<(&'static str, &'static str)> {
    let headers = request::headers(cx);
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let origin = match headers.get("origin") {
        Some(val) => match val.to_str() {
            Ok(s) => Some(s),
            Err(_) => return Some(("http.origin", "Cross-origin requests are disabled")),
        },
        None => None,
    };
    validate_host_origin(&app_context::<AppState>(cx).allowed_hosts, host, origin)
}
async fn security(cx: &Cx, body: Body, next: Next<'_>) -> topcoat::Result<Response> {
    let mut response = if let Some((code, message)) = check_origin(cx) {
        error(cx, StatusCode::FORBIDDEN, code, message)?
    } else {
        match next.run(cx, body).await {
            Ok(response) => response,
            Err(failure) => {
                // Preserve framework status/Allow headers while giving agent callers
                // the same JSON envelope on extractor and routing failures.
                let framework = failure.into_response(cx)?;
                let status = framework.status();
                let (code, message) = match status {
                    StatusCode::NOT_FOUND => ("http.not_found", "Unknown route"),
                    StatusCode::METHOD_NOT_ALLOWED => ("http.method", "Method not allowed"),
                    StatusCode::PAYLOAD_TOO_LARGE => (
                        "request.invalid",
                        "Request body exceeds the permitted limit",
                    ),
                    StatusCode::BAD_REQUEST => ("request.invalid", "Invalid request"),
                    _ => ("http.failed", "Request failed"),
                };
                let mut response = error(cx, status, code, message)?;
                if let Some(allow) = framework.headers().get("allow") {
                    response.headers_mut().insert("allow", allow.clone());
                }
                response
            }
        }
    };
    let headers = response.headers_mut();
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("content-security-policy", HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"));
    Ok(response)
}
pub fn router(state: AppState) -> Router {
    Router::builder()
        .app_context(state)
        .compression(
            Compression::new()
                .level(CompressionLevel::Fastest)
                .min_size(1024),
        )
        .trailing_slash(TrailingSlash::Strict)
        // Pinto's pathless security layer checks *all* methods and routes,
        // including GET and missing routes, and returns structured JSON errors.
        .origin_policy(OriginPolicy::dangerous_disable())
        .layer(BodyLimit::max(UPLOAD_LIMIT))
        .layer(LayerFn::new(None::<&str>, |cx, body, next| {
            Box::pin(security(cx, body, next))
        }))
        .route(index)
        .route(favicon)
        .route(statement_script)
        .route(app_script)
        .route(stylesheet)
        .route(leather_texture)
        .route(parchment_texture)
        .route(capabilities)
        .route(summary)
        .route(snapshot_response)
        .route(diagnostics)
        .route(accounts)
        .route(entry_page)
        .route(account_balances)
        .route(dashboard)
        .route(financial_reports)
        .route(events)
        .route(validate)
        .route(upload_settings)
        .route(upload_document)
        .build()
}
#[route(GET "/")]
async fn index() -> topcoat::Result<Html<&'static str>> {
    Ok(Html(include_str!("ui/index.html")))
}
#[route(GET "/favicon.svg")]
async fn favicon(cx: &Cx) -> topcoat::Result<Response> {
    (
        [("content-type", "image/svg+xml")],
        include_str!("ui/favicon.svg"),
    )
        .into_response(cx)
}
#[route(GET "/statement.js")]
async fn statement_script(cx: &Cx) -> topcoat::Result<Response> {
    (
        [("content-type", "text/javascript; charset=utf-8")],
        include_str!("ui/statement.js"),
    )
        .into_response(cx)
}
#[route(GET "/app.js")]
async fn app_script(cx: &Cx) -> topcoat::Result<Response> {
    (
        [("content-type", "text/javascript; charset=utf-8")],
        include_str!("ui/app.js"),
    )
        .into_response(cx)
}
#[route(GET "/style.css")]
async fn stylesheet(cx: &Cx) -> topcoat::Result<Response> {
    (
        [("content-type", "text/css; charset=utf-8")],
        include_str!("ui/style.css"),
    )
        .into_response(cx)
}
#[route(GET "/leather.svg")]
async fn leather_texture(cx: &Cx) -> topcoat::Result<Response> {
    (
        [("content-type", "image/svg+xml")],
        include_str!("ui/leather.svg"),
    )
        .into_response(cx)
}
#[route(GET "/parchment.svg")]
async fn parchment_texture(cx: &Cx) -> topcoat::Result<Response> {
    (
        [("content-type", "image/svg+xml")],
        include_str!("ui/parchment.svg"),
    )
        .into_response(cx)
}
#[route(GET "/api/capabilities")]
async fn capabilities() -> topcoat::Result<Json<serde_json::Value>> {
    Ok(Json(api::capabilities()))
}
#[route(GET "/api/uploads")]
async fn upload_settings(cx: &Cx) -> topcoat::Result<Response> {
    let directory = &app_context::<AppState>(cx).upload_dir;
    Json(json!({"schema_version":1,"enabled":directory.is_some(),"directory":directory,"max_bytes":UPLOAD_LIMIT})).into_response(cx)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadQuery {
    filename: String,
}
#[route(POST "/api/uploads")]
async fn upload_document(cx: &Cx, body: Body) -> topcoat::Result<Response> {
    let Some(directory) = app_context::<AppState>(cx).upload_dir.clone() else {
        return error(
            cx,
            StatusCode::FORBIDDEN,
            "upload.disabled",
            "Document uploads are disabled",
        );
    };
    let input: UploadQuery = match query(cx) {
        Ok(input) => input,
        Err(_) => {
            return error(
                cx,
                StatusCode::BAD_REQUEST,
                "upload.filename",
                "Expected a filename",
            );
        }
    };
    let name = &input.filename;
    if !is_valid_upload_filename(name) {
        return error(
            cx,
            StatusCode::BAD_REQUEST,
            "upload.filename",
            "Use a filename of 1–200 bytes without path separators, control characters, or a leading dot",
        );
    }
    let bytes = Bytes::from_request(cx, body).await?;
    if bytes.is_empty() {
        return error(
            cx,
            StatusCode::BAD_REQUEST,
            "upload.empty",
            "The document is empty",
        );
    }
    let path = directory.join(name);
    // Exclusive creation also refuses existing symlinks.
    let mut file = match tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .await
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return error(
                cx,
                StatusCode::CONFLICT,
                "upload.exists",
                "That filename already exists; choose another name",
            );
        }
        Err(_) => {
            return error(
                cx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "upload.write",
                "Unable to create the document in the upload directory",
            );
        }
    };
    if file.write_all(&bytes).await.is_err() || file.sync_all().await.is_err() {
        drop(file);
        let _ = tokio::fs::remove_file(&path).await;
        return error(
            cx,
            StatusCode::INTERNAL_SERVER_ERROR,
            "upload.write",
            "Unable to save the document",
        );
    }
    (
        StatusCode::CREATED,
        Json(json!({"schema_version":1,"filename":name,"bytes":bytes.len(),"directory":directory})),
    )
        .into_response(cx)
}
#[route(GET "/api/summary")]
async fn summary(cx: &Cx) -> topcoat::Result<Response> {
    Json(api::summary(&app_context::<AppState>(cx).snapshot())).into_response(cx)
}
#[route(GET "/api/snapshot")]
async fn snapshot_response(cx: &Cx) -> topcoat::Result<Response> {
    Json(&*app_context::<AppState>(cx).snapshot()).into_response(cx)
}
#[route(GET "/api/diagnostics")]
async fn diagnostics(cx: &Cx) -> topcoat::Result<Response> {
    Json(&app_context::<AppState>(cx).snapshot().diagnostics).into_response(cx)
}
#[route(GET "/api/accounts")]
async fn accounts(cx: &Cx) -> topcoat::Result<Response> {
    Json(&app_context::<AppState>(cx).snapshot().accounts).into_response(cx)
}
fn query<T: DeserializeOwned>(cx: &Cx) -> Result<T, String> {
    // Keep the existing URL-encoded API semantics, including empty values and
    // duplicate/unknown field rejection, independent of framework defaults.
    serde_urlencoded::from_str(request::uri(cx).query().unwrap_or("")).map_err(|e| e.to_string())
}
fn filter(cx: &Cx) -> Result<api::Filter, String> {
    let filter: api::Filter = query(cx)?;
    filter.validate()?;
    Ok(filter)
}
#[route(GET "/api/reports")]
async fn financial_reports(cx: &Cx) -> topcoat::Result<Response> {
    let query: reports::Query = match query(cx) {
        Ok(q) => q,
        Err(e) => return error(cx, StatusCode::BAD_REQUEST, "request.invalid", e),
    };
    let snapshot = app_context::<AppState>(cx).snapshot();
    if !snapshot.valid {
        return error(
            cx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "ledger.invalid",
            "Fix ledger errors before viewing financial reports.",
        );
    }
    match tokio::task::spawn_blocking(move || reports::build(&snapshot, query)).await {
        Ok(Ok(report)) => Json(report).into_response(cx),
        Ok(Err(message)) => error(cx, StatusCode::BAD_REQUEST, "request.invalid", message),
        Err(_) => error(
            cx,
            StatusCode::INTERNAL_SERVER_ERROR,
            "report.failed",
            "Report worker failed",
        ),
    }
}
#[route(GET "/api/entries")]
async fn entry_page(cx: &Cx) -> topcoat::Result<Response> {
    let f = match filter(cx) {
        Ok(f) => f,
        Err(e) => return error(cx, StatusCode::BAD_REQUEST, "request.invalid", e),
    };
    let snapshot = app_context::<AppState>(cx).snapshot();
    Json(api::entries(&snapshot, &f).expect("validated filter")).into_response(cx)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountQuery {
    account: Option<String>,
}
#[route(GET "/api/balances")]
async fn account_balances(cx: &Cx) -> topcoat::Result<Response> {
    match query::<AccountQuery>(cx) {
        Ok(q) => Json(api::balances(
            &app_context::<AppState>(cx).snapshot(),
            q.account.as_deref(),
        ))
        .into_response(cx),
        Err(e) => error(cx, StatusCode::BAD_REQUEST, "request.invalid", e),
    }
}
#[route(GET "/api/dashboard")]
async fn dashboard(cx: &Cx) -> topcoat::Result<Response> {
    let f = match filter(cx) {
        Ok(f) => f,
        Err(e) => return error(cx, StatusCode::BAD_REQUEST, "request.invalid", e),
    };
    let snapshot = app_context::<AppState>(cx).snapshot();
    Json(json!({"summary":api::summary(&snapshot),"page":api::entries(&snapshot,&f).expect("validated filter"),"accounts":snapshot.accounts.keys().collect::<Vec<_>>(),"balances":api::balances(&snapshot,f.account.as_deref()),"diagnostics":snapshot.diagnostics.iter().take(100).collect::<Vec<_>>(),"diagnostic_count":snapshot.diagnostics.len()})).into_response(cx)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextInput {
    text: String,
}
#[route(POST "/api/validate")]
async fn validate(cx: &Cx, body: Body) -> topcoat::Result<Response> {
    let is_json = request::content_type(cx)
        .and_then(|value| value.parse::<mime::Mime>().ok())
        .is_some_and(|value| {
            value.type_() == mime::APPLICATION
                && (value.subtype() == mime::JSON || value.suffix() == Some(mime::JSON))
        });
    if !is_json {
        return error(
            cx,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "request.invalid",
            "Expected Content-Type: application/json",
        );
    }
    // Use Topcoat's bounded extractor even though JSON decoding is explicit;
    // Pinto keeps its existing 400 syntax / 422 data / 415 media-type contract.
    let bytes = Bytes::from_request(cx, body).await?;
    if bytes.len() > 1024 * 1024 {
        return error(
            cx,
            StatusCode::PAYLOAD_TOO_LARGE,
            "request.invalid",
            "Request body exceeds 1 MiB",
        );
    }
    let text = match serde_json::from_slice::<TextInput>(&bytes) {
        Ok(input) => input.text,
        Err(e) => {
            let status = if e.is_data() {
                StatusCode::UNPROCESSABLE_ENTITY
            } else {
                StatusCode::BAD_REQUEST
            };
            return error(cx, status, "request.invalid", e.to_string());
        }
    };
    match tokio::task::spawn_blocking(move || loader::from_text(&text)).await {
        Ok(s) => Json(s).into_response(cx),
        Err(_) => error(
            cx,
            StatusCode::INTERNAL_SERVER_ERROR,
            "validation.failed",
            "Validation worker failed",
        ),
    }
}
#[route(GET "/api/events")]
async fn events(cx: &Cx) -> topcoat::Result<Response> {
    let mut receiver = app_context::<AppState>(cx).ledger.subscribe();
    Sse::new(async_stream::stream! {
        loop {
            let snapshot = receiver.borrow_and_update().clone();
            yield Ok::<_, topcoat::Error>(Event::new().event("revision").id(&snapshot.revision).data(json!({"revision":snapshot.revision,"valid":snapshot.valid}).to_string()));
            if receiver.changed().await.is_err() { break; }
        }
    }).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))).into_response(cx)
}
/// Publish only complete snapshots. Errors are published too, so the UI cannot go stale silently.
pub async fn refresh(state: &AppState, path: PathBuf) -> Result<bool, String> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        // Serialize refreshes through publication, so concurrent callers cannot
        // publish an older scan after a newer one.
        let mut caches = state
            .cache
            .lock()
            .map_err(|_| "Reload cache lock failed".to_owned())?;
        let (loader_cache, eval_cache) = &mut *caches;
        let prev = state.snapshot();
        if let Some(loaded) = loader_cache.read_if_changed(path, &prev.revision) {
            let snapshot = engine::evaluate_incremental(
                eval_cache,
                Some(&prev),
                loaded.parsed,
                loaded.files,
                loaded.revision,
            );
            state.ledger.send_replace(Arc::new(snapshot));
            Ok(true)
        } else {
            Ok(false)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}
pub async fn serve(
    path: PathBuf,
    address: SocketAddr,
    poll: Duration,
    allowed_hosts: Vec<String>,
    upload_dir: Option<PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    let initial_path = path.clone();
    let mut state = tokio::task::spawn_blocking(move || {
        let mut loader_cache = loader::Cache::default();
        let mut eval_cache = engine::EvalCache::default();
        let loaded = loader_cache.read(initial_path);
        let snapshot = engine::evaluate_incremental(
            &mut eval_cache,
            None,
            loaded.parsed,
            loaded.files,
            loaded.revision,
        );
        let mut state = AppState::new(snapshot);
        state.cache = Arc::new(Mutex::new((loader_cache, eval_cache)));
        state
    })
    .await?;
    if let Some(directory) = upload_dir {
        state.set_upload_dir(directory)?;
    }
    state.allow_host(address.ip().to_string());
    for hostname in allowed_hosts {
        state.allow_host(hostname);
    }
    let listener = tokio::net::TcpListener::bind(address).await?;
    eprintln!("Pinto listening on http://{}", listener.local_addr()?);
    let worker_state = state.clone();
    let worker = tokio::spawn(async move {
        let mut interval = tokio::time::interval(poll);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if refresh(&worker_state, path.clone()).await.is_err() {
                eprintln!("Pinto reload worker failed");
            }
        }
    });
    let service = RouterService::new(router(state)).shutdown_timeout(Duration::from_secs(5));
    let result = topcoat::serve(listener, service).await;
    worker.abort();
    result?;
    Ok(())
}
