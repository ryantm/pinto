use http_body_util::BodyExt;
use pinto::{api, loader, model::*, web};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;
use topcoat::router::{Body, StatusCode, request::Request};

fn write(root: &Path, name: &str, text: &str) {
    let p = root.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
const OPEN: &str = "2024-01-01 open Assets:Cash\n2024-01-01 open Equity:Start\n";
const TX: &str = "2024-01-02 * \"Invented entry\"\n  Assets:Cash 7.25 USD\n  Equity:Start\n";
#[test]
fn recursive_globs_deduplicate_and_detect_cycles() {
    let d = tempdir().unwrap();
    let root = d.path();
    write(
        root,
        "main.bean",
        &format!("{OPEN}include \"parts/**/*.bean\"\ninclude \"parts/one.bean\"\n"),
    );
    write(root, "parts/one.bean", TX);
    let s = loader::load(root.join("main.bean"));
    assert!(s.valid, "{:?}", s.diagnostics);
    assert_eq!(s.files.len(), 2);
    assert_eq!(s.entries.len(), 3);
    write(root, "parts/cycle.bean", "include \"../main.bean\"\n");
    let s = loader::load(root.join("main.bean"));
    assert!(!s.valid);
    assert!(s.diagnostics.iter().any(|d| d.code == "include.cycle"));
}
#[tokio::test]
async fn watch_detects_edit_create_delete_rename_missing_include_and_recovery() {
    let d = tempdir().unwrap();
    let root = d.path();
    let path = root.join("main.bean");
    write(
        root,
        "main.bean",
        &format!("{OPEN}include \"parts/**/*.bean\"\n"),
    );
    let state = web::AppState::new(loader::load(&path));
    let mut receiver = state.ledger.subscribe();
    assert!(!web::refresh(&state, path.clone()).await.unwrap());
    write(root, "parts/new/entry.bean", TX);
    assert!(web::refresh(&state, path.clone()).await.unwrap());
    assert!(receiver.has_changed().unwrap());
    receiver.borrow_and_update();
    assert_eq!(state.snapshot().entries.len(), 3);
    // Same-size edit must not be hidden by timestamp granularity or stale caches.
    let previous_mtime = fs::metadata(root.join("parts/new/entry.bean"))
        .unwrap()
        .modified()
        .unwrap();
    write(root, "parts/new/entry.bean", &TX.replace("7.25", "8.25"));
    fs::File::options()
        .write(true)
        .open(root.join("parts/new/entry.bean"))
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(previous_mtime))
        .unwrap();
    assert!(web::refresh(&state, path.clone()).await.unwrap());
    assert_eq!(
        state.snapshot().balances["Assets:Cash"]["USD"].to_string(),
        "8.25"
    );
    fs::rename(
        root.join("parts/new/entry.bean"),
        root.join("parts/new/moved.bean"),
    )
    .unwrap();
    assert!(web::refresh(&state, path.clone()).await.unwrap());
    assert_eq!(state.snapshot().entries.len(), 3);
    fs::remove_file(root.join("parts/new/moved.bean")).unwrap();
    assert!(web::refresh(&state, path.clone()).await.unwrap());
    assert_eq!(state.snapshot().entries.len(), 2);
    write(
        root,
        "main.bean",
        &format!("{OPEN}include \"outside.bean\"\n"),
    );
    assert!(web::refresh(&state, path.clone()).await.unwrap());
    assert!(!state.snapshot().valid);
    write(root, "outside.bean", TX);
    assert!(web::refresh(&state, path.clone()).await.unwrap());
    assert!(state.snapshot().valid);
    fs::remove_file(&path).unwrap();
    assert!(web::refresh(&state, path.clone()).await.unwrap());
    assert!(!state.snapshot().valid);
    write(root, "main.bean", OPEN);
    assert!(web::refresh(&state, path).await.unwrap());
    assert!(state.snapshot().valid);
}
#[test]
fn documents_discovered_without_reading_contents() {
    let d = tempdir().unwrap();
    let root = d.path();
    write(
        root,
        "main.bean",
        &format!("{OPEN}option \"documents\" \"docs\"\n"),
    );
    write(
        root,
        "docs/Assets/Cash/2024-01-03.statement.pdf",
        "not a real document",
    );
    write(root, "docs/Equity/Start/2024-01-03.scan.pdf", "invented");
    write(root, "docs/Assets/Cash/2024-01-03.receipt.pdf", "invented");
    let path = root.join("main.bean");
    let s = loader::load(&path);
    assert!(s.valid, "{:?}", s.diagnostics);
    let documents: Vec<_> = s
        .entries
        .iter()
        .filter_map(|entry| match &entry.directive {
            Directive::Document { path, .. } if entry.generated => {
                Path::new(path).file_name()?.to_str()
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        documents,
        [
            "2024-01-03.receipt.pdf",
            "2024-01-03.statement.pdf",
            "2024-01-03.scan.pdf"
        ]
    );
    assert!(
        loader::Cache::default()
            .read_if_changed(path, &s.revision)
            .is_none()
    );
}

#[test]
fn cached_loading_matches_fresh_loading_through_document_and_graph_changes() {
    let d = tempdir().unwrap();
    let root = d.path();
    let path = root.join("main.bean");
    let mut cache = loader::Cache::default();
    let mut revision = String::new();
    let mut check = || {
        let fresh = loader::read(&path);
        let cached = cache
            .read_if_changed(&path, &revision)
            .expect("changed graph");
        assert_eq!(cached.revision, fresh.revision);
        assert_eq!(
            serde_json::to_value(&cached.parsed).unwrap(),
            serde_json::to_value(&fresh.parsed).unwrap()
        );
        revision = cached.revision;
        assert!(cache.read_if_changed(&path, &revision).is_none());
    };
    write(
        root,
        "main.bean",
        &format!("{OPEN}include \"child.bean\"\noption \"documents\" \"docs\"\n"),
    );
    write(
        root,
        "child.bean",
        "2024-01-03 document Assets:Cash \"explicit.pdf\"\n",
    );
    check(); // Missing documents and directory errors must also be repeatable.
    write(root, "explicit.pdf", "invented");
    write(
        root,
        "docs/Assets/Cash/2024-01-04.statement.pdf",
        "invented",
    );
    check();
    fs::remove_file(root.join("explicit.pdf")).unwrap();
    fs::remove_file(root.join("docs/Assets/Cash/2024-01-04.statement.pdf")).unwrap();
    check();
    write(root, "child.bean", "include \"main.bean\"\n");
    check(); // Cached includes still detect cycles.
    write(root, "child.bean", "include \"nested/*.bean\"\n");
    write(root, "nested/new.bean", TX);
    check();
    write(root, "main.bean", OPEN);
    check(); // Removing an include prunes its entries and diagnostics.
    // Opening a new account invalidates cached document discovery so pre-existing
    // documents under that account directory are discovered on the next poll.
    write(root, "docs/Assets/Vault/2024-01-06.receipt.pdf", "invented");
    write(
        root,
        "main.bean",
        &format!("{OPEN}include \"parts/**/*.bean\"\noption \"documents\" \"docs\"\n"),
    );
    write(
        root,
        "parts/sub/accounts.bean",
        "2024-01-01 open Assets:Cash\n",
    );
    check();
    write(
        root,
        "parts/sub/accounts.bean",
        "2024-01-01 open Assets:Vault\n",
    );
    check();
    let final_loaded = cache.read(&path);
    assert!(final_loaded.parsed.entries.iter().any(|e| matches!(
        &e.directive,
        Directive::Document { account, .. } if e.generated && account == "Assets:Vault"
    )));
}

#[test]
fn streaming_agent_response_matches_dispatch() {
    let s = loader::from_text(&format!("{OPEN}{TX}"));
    for raw in [
        json!({"id": 1, "method": "summary"}),
        json!({"id": 2, "method": "entries", "params": {"account": "Assets", "limit": 10}}),
        json!({"id": 3, "method": "balances", "params": {"account": "Assets:Cash"}}),
        json!({"id": 4, "method": "reports", "params": {"as_of": "2024-01-31", "from": "2024-01-01", "balance_only": true}}),
        json!({"id": 5, "method": "accounts"}),
        json!({"id": 6, "method": "diagnostics"}),
        json!({"id": 7, "method": "unknown_method"}),
        json!({"id": 8, "method": "summary", "params": {"extra": 1}}),
    ] {
        let req_a: api::Request = serde_json::from_value(raw.clone()).unwrap();
        let req_b: api::Request = serde_json::from_value(raw).unwrap();
        let dispatched = api::dispatch(&s, req_a);
        let mut buf = Vec::new();
        api::write_response(&s, req_b, &mut buf).unwrap();
        let streamed: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(streamed, dispatched);
    }
}

#[tokio::test]
async fn explicit_host_allowlist_preserves_origin_checks() {
    let mut state = web::AppState::new(loader::from_text(OPEN));
    state.allow_host("ledger.example".into());
    let app = web::router(state);
    for (host, origin, status) in [
        (
            "ledger.example:8082",
            "http://ledger.example:8082",
            StatusCode::OK,
        ),
        (
            "LEDGER.example:8082",
            "http://LEDGER.example:8082",
            StatusCode::OK,
        ),
        (
            "ledger.example:8082",
            "http://attacker.example",
            StatusCode::FORBIDDEN,
        ),
        (
            "attacker.example:8082",
            "http://attacker.example:8082",
            StatusCode::FORBIDDEN,
        ),
    ] {
        let r = app
            .handle(
                Request::builder()
                    .uri("/api/summary")
                    .header("host", host)
                    .header("origin", origin)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(r.status(), status);
    }
}
#[tokio::test]
async fn http_api_paginates_validates_filters_and_blocks_cross_origin() {
    let s = loader::from_text(&format!("{OPEN}{TX}"));
    let app = web::router(web::AppState::new(s));
    let response = app
        .handle(
            Request::builder()
                .uri("/api/entries?kind=transaction&limit=1")
                .header("host", "localhost:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["total"], 1);
    assert_eq!(body["entries"][0]["postings"][0]["units"]["number"], "7.25");
    for uri in [
        "/api/entries?limit=0",
        "/api/entries?limit=1001",
        "/api/entries?unknown=field",
        "/api/entries?from=bad",
        "/api/entries?from=",
        "/api/entries?limit=1&limit=2",
    ] {
        let r = app
            .handle(
                Request::builder()
                    .uri(uri)
                    .header("host", "localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }
    let r = app
        .handle(
            Request::builder()
                .uri("/api/snapshot")
                .header("host", "attacker.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = app
        .handle(
            Request::builder()
                .uri("/api/snapshot")
                .header("host", "localhost")
                .header("origin", "https://attacker.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}
#[tokio::test]
async fn sse_sends_initial_revision_and_current_validation_state() {
    let s = loader::from_text(OPEN);
    let state = web::AppState::new(s.clone());
    let app = web::router(state.clone());
    let r = app
        .handle(
            Request::builder()
                .uri("/api/events")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    let mut body = r.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = std::str::from_utf8(frame.data_ref().unwrap()).unwrap();
    assert!(text.contains("event: revision"));
    assert!(text.contains(&s.revision));
    assert!(text.contains("\"valid\":true"));
    let invalid = loader::from_text("2024-01-01 *\n  Assets:Missing 1 USD\n");
    assert!(!invalid.valid);
    state
        .ledger
        .send_replace(std::sync::Arc::new(invalid.clone()));
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = std::str::from_utf8(frame.data_ref().unwrap()).unwrap();
    assert!(text.contains(&invalid.revision));
    assert!(text.contains("\"valid\":false"));
    // Reconnecting clients always receive the latest state, even with an old ID.
    let response = app
        .handle(
            Request::builder()
                .uri("/api/events")
                .header("host", "localhost")
                .header("last-event-id", &s.revision)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    let mut reconnect = response.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), reconnect.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        std::str::from_utf8(frame.data_ref().unwrap())
            .unwrap()
            .contains(&invalid.revision)
    );
}
#[test]
fn agent_protocol_and_filters() {
    let s = loader::from_text(&format!("{OPEN}{TX}"));
    let result=api::dispatch(&s,serde_json::from_value(json!({"id":"demo","method":"entries","params":{"account":"Assets","kind":"transaction"}})).unwrap());
    assert_eq!(result["id"], "demo");
    assert_eq!(result["result"]["total"], 1);
    let result = api::dispatch(
        &s,
        serde_json::from_value(json!({"id":1,"method":"entries","params":{"bogus":true}})).unwrap(),
    );
    assert_eq!(result["ok"], false);
    let result = api::dispatch(
        &s,
        serde_json::from_value(
            json!({"id":2,"method":"validate","params":{"text":"include \"private.bean\""}}),
        )
        .unwrap(),
    );
    assert_eq!(result["result"]["valid"], false);
}

#[tokio::test]
async fn report_http_and_agent_contracts_reject_invalid_inputs() {
    let snapshot = loader::from_text(&format!("{OPEN}{TX}"));
    let app = web::router(web::AppState::new(snapshot.clone()));
    for (query, status) in [
        (
            "as_of=2024-03-31&from=2024-01-01&interval=quarter",
            StatusCode::OK,
        ),
        ("as_of=invalid", StatusCode::BAD_REQUEST),
        ("unknown=field", StatusCode::BAD_REQUEST),
        ("interval=weekly", StatusCode::BAD_REQUEST),
        ("as_of=2024-03-31&from=2025-01-01", StatusCode::BAD_REQUEST),
    ] {
        let response = app
            .handle(
                Request::builder()
                    .uri(format!("/api/reports?{query}"))
                    .header("host", "localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            let body: Value =
                serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                    .unwrap();
            assert_eq!(body["balance_sheet"]["net_worth"]["amount"], "7.25");
            assert_eq!(body["periods"].as_array().unwrap().len(), 1);
        }
    }
    let response = api::dispatch(&snapshot, serde_json::from_value(json!({"id":"report", "method":"reports", "params":{"as_of":"2024-03-31", "from":"2024-01-01"}})).unwrap());
    assert_eq!(response["ok"], true);
    assert_eq!(response["result"]["periods"].as_array().unwrap().len(), 3);
    let invalid = web::router(web::AppState::new(loader::from_text(
        "2024-01-01 *\n  Assets:Missing 1 USD\n",
    )));
    let response = invalid
        .handle(
            Request::builder()
                .uri("/api/reports")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

fn assert_security_headers(response: &topcoat::router::response::Response) {
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    assert!(
        response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
}

#[tokio::test]
async fn routing_assets_and_errors_keep_security_and_json_contracts() {
    let app = web::router(web::AppState::new(loader::from_text(OPEN)));
    for (path, content_type, contents) in [
        (
            "/",
            "text/html; charset=utf-8",
            include_str!("../src/ui/index.html"),
        ),
        (
            "/app.js",
            "text/javascript; charset=utf-8",
            include_str!("../src/ui/app.js"),
        ),
        (
            "/statement.js",
            "text/javascript; charset=utf-8",
            include_str!("../src/ui/statement.js"),
        ),
        (
            "/style.css",
            "text/css; charset=utf-8",
            include_str!("../src/ui/style.css"),
        ),
        (
            "/favicon.svg",
            "image/svg+xml",
            include_str!("../src/ui/favicon.svg"),
        ),
        (
            "/leather.svg",
            "image/svg+xml",
            include_str!("../src/ui/leather.svg"),
        ),
        (
            "/parchment.svg",
            "image/svg+xml",
            include_str!("../src/ui/parchment.svg"),
        ),
    ] {
        for method in ["GET", "HEAD"] {
            let response = app
                .handle(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("host", "localhost")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{method} {path}");
            assert_eq!(response.headers()["content-type"], content_type);
            assert_security_headers(&response);
            // Topcoat's HTTP transport suppresses HEAD bodies. Check the
            // transport behavior in server-smoke.mjs; GET checks the asset here.
            if method == "GET" {
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                assert_eq!(bytes.as_ref(), contents.as_bytes());
            }
        }
    }
    for (method, path, host, origin, status, code) in [
        ("GET", "/missing", "localhost", None, 404, "http.not_found"),
        (
            "GET",
            "/api/summary/",
            "localhost",
            None,
            404,
            "http.not_found",
        ),
        (
            "POST",
            "/api/summary",
            "localhost",
            None,
            405,
            "http.method",
        ),
        (
            "GET",
            "/missing",
            "attacker.example",
            None,
            403,
            "http.host",
        ),
        (
            "OPTIONS",
            "/api/validate",
            "localhost",
            Some("https://attacker.example"),
            403,
            "http.origin",
        ),
        (
            "POST",
            "/api/validate",
            "localhost",
            Some("null"),
            403,
            "http.origin",
        ),
        (
            "GET",
            "/api/events",
            "localhost",
            Some("http://localhost:9999"),
            403,
            "http.origin",
        ),
        ("GET", "/api/summary", "", None, 403, "http.host"),
    ] {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", host);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let response = app.handle(request.body(Body::empty()).unwrap()).await;
        assert_eq!(response.status().as_u16(), status, "{method} {path}");
        assert_security_headers(&response);
        if status == 405 {
            assert!(
                response.headers()["allow"]
                    .to_str()
                    .unwrap()
                    .contains("GET")
            );
        }
        let data: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(data["schema_version"], 1);
        assert_eq!(data["error"]["code"], code);
    }
    let ipv6 = app
        .handle(
            Request::builder()
                .uri("/api/summary")
                .header("host", "[::1]:3000")
                .header("origin", "http://[::1]:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(ipv6.status(), StatusCode::OK);
}

#[tokio::test]
async fn validation_preserves_statuses_limits_and_never_loads_includes() {
    let app = web::router(web::AppState::new(loader::from_text(OPEN)));
    let valid = json!({"text":format!("{OPEN}{TX}")}).to_string();
    for (content_type, body, status) in [
        ("application/json", valid.clone(), 200),
        ("application/vnd.pinto+json; charset=utf-8", valid, 200),
        ("text/plain", "{}".into(), 415),
        ("application/json", "{".into(), 400),
        ("application/json", "{}".into(), 422),
        ("application/json", r#"{"text":10}"#.into(), 422),
        (
            "application/json",
            r#"{"text":"", "extra":true}"#.into(),
            422,
        ),
        (
            "application/json",
            json!({"text":" ".repeat(1024 * 1024)}).to_string(),
            413,
        ),
    ] {
        let response = app
            .handle(
                Request::builder()
                    .method("POST")
                    .uri("/api/validate")
                    .header("host", "localhost")
                    .header("origin", "http://localhost")
                    .header("content-type", content_type)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status().as_u16(), status);
        assert_security_headers(&response);
        let data: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        if status == 200 {
            assert_eq!(data["valid"], true);
        } else {
            assert_eq!(data["error"]["code"], "request.invalid");
        }
    }
    let d = tempdir().unwrap();
    write(d.path(), "synthetic.bean", OPEN);
    let input = json!({"text":format!("include {:?}\n", d.path().join("synthetic.bean"))});
    let response = app
        .handle(
            Request::builder()
                .method("POST")
                .uri("/api/validate")
                .header("host", "localhost")
                .header("content-type", "application/json")
                .body(Body::from(input.to_string()))
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let data: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(data["valid"], false);
    assert!(data["entries"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn document_uploads_are_bounded_confined_and_never_overwrite() {
    let directory = tempdir().unwrap();
    let mut state = web::AppState::new(loader::from_text(OPEN));
    state.set_upload_dir(directory.path().to_owned()).unwrap();
    let app = web::router(state);
    let settings = app
        .handle(
            Request::builder()
                .uri("/api/uploads")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(settings.status(), StatusCode::OK);
    let settings: Value =
        serde_json::from_slice(&settings.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(settings["enabled"], true);
    assert_eq!(settings["max_bytes"], 20 * 1024 * 1024);
    assert_eq!(settings["directory"], directory.path().to_str().unwrap());
    for (uri, origin, body, status, code) in [
        (
            "/api/uploads?filename=receipt.jpg",
            "http://localhost",
            vec![1, 2, 3],
            201,
            "",
        ),
        (
            "/api/uploads?filename=receipt.jpg",
            "http://localhost",
            vec![4],
            409,
            "upload.exists",
        ),
        (
            "/api/uploads?filename=..%2Foutside.pdf",
            "http://localhost",
            vec![4],
            400,
            "upload.filename",
        ),
        (
            "/api/uploads?filename=C%3A%5Coutside.pdf",
            "http://localhost",
            vec![4],
            400,
            "upload.filename",
        ),
        (
            "/api/uploads?filename=empty.pdf",
            "http://localhost",
            vec![],
            400,
            "upload.empty",
        ),
        (
            "/api/uploads?filename=blocked.pdf",
            "http://evil.test",
            vec![4],
            403,
            "http.origin",
        ),
        (
            "/api/uploads?filename=large.pdf",
            "http://localhost",
            vec![0; 20 * 1024 * 1024 + 1],
            413,
            "request.invalid",
        ),
    ] {
        let response = app
            .handle(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("host", "localhost")
                    .header("origin", origin)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status().as_u16(), status);
        assert_security_headers(&response);
        let data: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        if status != 201 {
            assert_eq!(data["error"]["code"], code);
        }
    }
    assert_eq!(
        fs::read(directory.path().join("receipt.jpg")).unwrap(),
        vec![1, 2, 3]
    );
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    let disabled = web::router(web::AppState::new(loader::from_text(OPEN)));
    let response = disabled
        .handle(
            Request::builder()
                .method("POST")
                .uri("/api/uploads?filename=file.pdf")
                .header("host", "localhost")
                .body(Body::from("test"))
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
