#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rbx_web::http::testing::{FakeClock, FakeTransport};
use rbx_web::http::{Body, HttpRequest};
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;
use crate::api::parse_param;

const KEY: &str = "sk-test-key-123456";
const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";

const UNIVERSE: &str = "GET apis/cloud/v2/universes/{universeId}";
const KEY_PATCH: &str = "PATCH apis/ads-management/v1/campaigns/{id}";
const COOKIE_ONLY: &str = "GET accountinformation/v1/users/{userId}/promotion-channels";
const PUBLIC: &str = "GET badges/v1/badges/metadata";

struct Outcome {
    code: i32,
    out: Vec<u8>,
    err: String,
    transport: FakeTransport,
}

impl Outcome {
    fn out(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }
    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }
}

fn lookup(name: &str) -> Option<String> {
    match name {
        "ROBLOX_API_KEY" => Some(KEY.to_owned()),
        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
        _ => None,
    }
}

fn no_credentials(_: &str) -> Option<String> {
    None
}

fn exec(args: &[&str], transport: FakeTransport) -> Outcome {
    exec_with(args, transport, &lookup)
}

fn exec_with(
    args: &[&str],
    transport: FakeTransport,
    env: &dyn Fn(&str) -> Option<String>,
) -> Outcome {
    exec_with_patches(args, transport, env, None)
}

fn exec_with_patches(
    args: &[&str],
    transport: FakeTransport,
    env: &dyn Fn(&str) -> Option<String>,
    patches: Option<&std::path::Path>,
) -> Outcome {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = std::iter::once("rbx-web")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .chain(patches.into_iter().flat_map(|directory| {
            [
                "--patches".to_owned(),
                directory.to_str().unwrap().to_owned(),
            ]
        }));
    let code = runtime.block_on(run(
        argv,
        env,
        transport.clone(),
        FakeClock::new(),
        &mut out,
        &mut err,
    ));
    Outcome {
        code,
        out,
        err: String::from_utf8_lossy(&err).into_owned(),
        transport,
    }
}

fn run_plain(args: &[&str]) -> Outcome {
    exec(args, FakeTransport::new())
}

fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

// ------------------------------------------------------ parameters

#[test]
fn param_values_are_typed() {
    let value = |text: &str| parse_param(text).unwrap().1;
    assert_eq!(value("a=123"), json!(123));
    assert_eq!(value("a=1.5"), json!(1.5));
    assert_eq!(value("a=true"), json!(true));
    assert_eq!(value("a=null"), Value::Null);
    assert_eq!(value("a=[1,2]"), json!([1, 2]));
    assert_eq!(value("a={\"x\":1}"), json!({"x": 1}));
    assert_eq!(value("a=\"123\""), json!("123"));
    assert_eq!(value("a=a b"), json!("a b"));
    assert_eq!(value("a=x=y"), json!("x=y"));
    assert_eq!(value("a="), json!(""));
    assert_eq!(parse_param("universeId=123").unwrap().0, "universeId");
}

#[test]
fn param_without_equals_is_an_error() {
    assert!(parse_param("novalue").is_err());
    assert!(parse_param("=5").is_err());
    let result = run_plain(&["api", "call", UNIVERSE, "-p", "novalue"]);
    assert_eq!(result.code, 64);
}

// ------------------------------------------------------------ list

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// How many operations the pinned document holds, which is how many `rbx-web api list` prints:
/// the built-in overlays change what an operation accepts and never how many there are. The
/// tests below count from the document and not from a figure, so they hold for whichever
/// snapshot is pinned.
fn document_operations() -> usize {
    let total = Spec::embedded().unwrap().len();
    assert!(total > 0);
    total
}

#[test]
fn list_prints_every_operation() {
    let total = document_operations();
    let result = run_plain(&["api", "list"]);
    assert_eq!(result.code, 0);
    assert_eq!(lines(&result.out()).len(), total);
    assert_eq!(result.err.trim(), format!("{total} operations"));
    let first = lines(&result.out())[0].to_owned();
    assert!(first.starts_with("key "), "{first}");
}

#[test]
fn list_auth_filters_add_up() {
    let count = |auth: &str| {
        let result = run_plain(&["api", "list", "--auth", auth]);
        assert_eq!(result.code, 0);
        let n = lines(&result.out()).len();
        assert!(
            lines(&result.out()).iter().all(|l| l.starts_with(auth)),
            "{auth}"
        );
        n
    };
    let (key, cookie, public) = (count("key"), count("cookie"), count("public"));
    assert!(key > 0 && cookie > 0 && public > 0);
    // Every operation has exactly one best auth, so the three lists partition the whole one.
    assert_eq!(key + cookie + public, document_operations());
    // Each list holds what the rule says, counted from the spec the command loads and not from a
    // figure: `key` if any transport accepts an API key, else `public` if any transport is
    // public, else `cookie`.
    let loaded = load_spec(None, &Dialect::RBX_WEB).unwrap().spec;
    let accepts_key = |op: &rbx_web::spec::Operation| op.transports.iter().any(|t| t.auth.api_key);
    let is_public =
        |op: &rbx_web::spec::Operation| op.transports.iter().any(|t| t.auth.is_public());
    assert_eq!(
        key,
        loaded.operations().filter(|op| accepts_key(op)).count()
    );
    assert_eq!(
        public,
        loaded
            .operations()
            .filter(|op| !accepts_key(op) && is_public(op))
            .count()
    );
}

#[test]
fn list_filter_matches_text() {
    let result = run_plain(&["api", "list", "--filter", "BADGES"]);
    assert_eq!(result.code, 0);
    let found = lines(&result.out()).len();
    assert!(found > 0 && found < document_operations());
    assert!(result.err.starts_with(&format!("{found} operations")));
    assert!(
        lines(&result.out())
            .iter()
            .any(|l| l.contains("badges/v1/badges/{badgeId}"))
    );
    let none = run_plain(&["api", "list", "--filter", "zzzz-no-such-thing"]);
    assert_eq!(none.out().len(), 0);
    assert_eq!(none.err.trim(), "0 operations");
}

#[test]
fn list_json_is_an_array_of_all_operations() {
    let result = run_plain(&["api", "list", "--json"]);
    let items: Vec<Value> = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(items.len(), document_operations());
    for key in [
        "id",
        "auth",
        "stability",
        "summary",
        "alias",
        "tags",
        "deprecated",
    ] {
        assert!(items[0].get(key).is_some(), "missing {key}");
    }
}

// -------------------------------------------------------- describe

#[test]
fn describe_shows_alias_parameter_and_auth() {
    let result = run_plain(&["api", "describe", UNIVERSE]);
    assert_eq!(result.code, 0);
    let text = result.out();
    assert!(text.contains("Cloud_GetUniverse"));
    assert!(text.contains("universeId (path, required)"));
    assert!(text.contains("api key"));
    assert!(text.contains("https://apis.roblox.com/cloud/v2/universes/{universeId}"));
    assert!(text.contains("rate limit:"));
}

#[test]
fn describe_by_alias_and_lowercase_id() {
    for name in [
        "Cloud_GetUniverse",
        "get apis/cloud/v2/universes/{universeid}",
    ] {
        let result = run_plain(&["api", "describe", name]);
        assert_eq!(result.code, 0, "{name}: {}", result.err);
        assert!(result.out().starts_with(&format!("id:         {UNIVERSE}")));
    }
}

#[test]
fn describe_twin_shows_two_transports() {
    let spec = Spec::embedded().unwrap();
    let twin = spec
        .operations()
        .find(|op| op.transports.len() >= 2)
        .unwrap();
    let result = run_plain(&["api", "describe", &twin.id]);
    assert_eq!(result.code, 0);
    assert!(result.out().contains("transport 1:"));
    assert!(result.out().contains("transport 2:"));
    let json_result = run_plain(&["api", "describe", &twin.id, "--json"]);
    let value: Value = serde_json::from_str(&json_result.out()).unwrap();
    assert_eq!(
        value["transports"].as_array().unwrap().len(),
        twin.transports.len()
    );
}

#[test]
fn describe_unknown_operation_suggests() {
    let result = run_plain(&["api", "describe", "frobnicate/badges"]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("error: unknown operation"));
    let suggestions: Vec<&str> = result.err.lines().filter(|l| l.starts_with("  ")).collect();
    assert!(!suggestions.is_empty() && suggestions.len() <= 5);
    assert_eq!(result.out().len(), 0);
}

// ------------------------------------------------------------ call

#[test]
fn call_pretty_prints_json() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"id": 5, "name": "x"}));
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out(), "{\n  \"id\": 5,\n  \"name\": \"x\"\n}\n");
    let requests = result.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].url,
        "https://apis.roblox.com/cloud/v2/universes/5"
    );
    assert_eq!(header(&requests[0], "x-api-key"), Some(KEY));
}

#[test]
fn call_prints_warnings_after_output() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(
        &[
            "api",
            "call",
            UNIVERSE,
            "-p",
            "universeId=5",
            "-p",
            "bogus=1",
        ],
        transport,
    );
    assert_eq!(result.code, 0);
    assert!(result.err.contains("warning: "), "{}", result.err);
    assert!(result.err.contains("bogus"));
}

#[test]
fn call_http_error_exits_1() {
    let transport = FakeTransport::new();
    transport.push_json(404, json!({"message": "Universe not found"}));
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.code, 1);
    assert!(result.err.starts_with("error: "), "{}", result.err);
    assert!(result.err.contains("404"));
    assert!(result.err.contains("Universe not found"));
    assert_eq!(result.out().len(), 0);
}

#[test]
fn call_missing_path_parameter_exits_1() {
    let result = run_plain(&["api", "call", UNIVERSE]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("universeId"), "{}", result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn call_unknown_operation_exits_1() {
    let result = run_plain(&["api", "call", "no such operation"]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("unknown operation"));
}

#[test]
fn call_anonymous_sends_no_credential() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(&["api", "call", PUBLIC, "--anonymous"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let requests = result.requests();
    assert!(header(&requests[0], "x-api-key").is_none());
    assert!(header(&requests[0], "cookie").is_none());
}

#[test]
fn call_key_only_refuses_cookie_operation() {
    let result = exec_with(
        &["api", "call", COOKIE_ONLY, "-p", "userId=1", "--key-only"],
        FakeTransport::new(),
        &|name| (name == "ROBLOSECURITY").then(|| COOKIE.to_owned()),
    );
    assert_eq!(result.code, 1);
    assert!(result.err.contains("key-only"), "{}", result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn call_inline_body_is_sent_as_json() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(
        &[
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body",
            "{\"name\":\"n\"}",
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.requests()[0].body,
        Some(Body::Json(json!({"name": "n"})))
    );
}

#[test]
fn call_body_file_json_and_binary() {
    let json_path = scratch("body.json");
    std::fs::write(&json_path, "{\"a\": [1]}").unwrap();
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(
        &[
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body-file",
            json_path.to_str().unwrap(),
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.requests()[0].body,
        Some(Body::Json(json!({"a": [1]})))
    );

    let bin_path = scratch("body.bin");
    std::fs::write(&bin_path, [0u8, 159, 146, 150]).unwrap();
    for (extra, expected) in [
        (vec![], "application/octet-stream"),
        (vec!["--content-type", "image/png"], "image/png"),
    ] {
        let transport = FakeTransport::new();
        transport.push_json(200, json!({}));
        let mut args = vec![
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body-file",
            bin_path.to_str().unwrap(),
        ];
        args.extend(extra);
        let result = exec(&args, transport);
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(
            result.requests()[0].body,
            Some(Body::Bytes {
                content_type: expected.to_owned(),
                data: vec![0, 159, 146, 150],
            })
        );
    }
}

#[test]
fn call_missing_body_file_exits_1() {
    let path = scratch("does-not-exist.json");
    let _ = std::fs::remove_file(&path);
    let result = run_plain(&[
        "api",
        "call",
        KEY_PATCH,
        "-p",
        "id=7",
        "--body-file",
        path.to_str().unwrap(),
    ]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("cannot read body file"));
}

#[test]
fn call_output_writes_the_file() {
    let path = scratch("response.json");
    let _ = std::fs::remove_file(&path);
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"ok": true}));
    let result = exec(
        &[
            "api",
            "call",
            UNIVERSE,
            "-p",
            "universeId=5",
            "--output",
            path.to_str().unwrap(),
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out().len(), 0);
    let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(written, json!({"ok": true}));
}

#[test]
fn call_binary_response_without_output_prints_a_note() {
    let transport = FakeTransport::new();
    transport.push_response(
        200,
        vec![("content-type".to_owned(), "image/png".to_owned())],
        vec![0u8, 159, 146, 150, 255],
    );
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.code, 0);
    assert!(result.out.is_empty());
    assert!(result.err.contains("5 bytes"), "{}", result.err);
    assert!(result.err.contains("--output"));
}

#[test]
fn call_text_response_is_written_raw() {
    let transport = FakeTransport::new();
    transport.push_response(
        200,
        vec![("content-type".to_owned(), "text/plain".to_owned())],
        "hello",
    );
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.out(), "hello");
}

// --------------------------------------------------------- dry run

#[test]
fn dry_run_redacts_and_sends_nothing() {
    let transport = FakeTransport::new();
    let result = exec(
        &[
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body",
            "{\"a\":1}",
            "--dry-run",
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let text = result.out();
    assert!(text.starts_with("PATCH https://apis.roblox.com/"), "{text}");
    assert!(text.contains("x-api-key: [redacted]"));
    assert!(text.contains("credential: API key"));
    assert!(text.contains("\"a\": 1"));
    assert!(result.requests().is_empty());
    for stream in [text.as_str(), result.err.as_str()] {
        assert!(!stream.contains(KEY));
        assert!(!stream.contains(COOKIE));
    }
}

#[test]
fn dry_run_redacts_the_cookie() {
    let result = exec(
        &["api", "call", COOKIE_ONLY, "-p", "userId=1", "--dry-run"],
        FakeTransport::new(),
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("cookie: [redacted]"));
    assert!(result.out().contains("credential: cookie"));
    assert!(!result.out().contains("cookievalue987"));
    assert!(result.requests().is_empty());
}

#[test]
fn dry_run_without_credentials_still_works_for_public_operations() {
    let result = exec_with(
        &["api", "call", PUBLIC, "--dry-run"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("credential: none"));
}

// ------------------------------------------------------- version, clap

#[test]
fn body_and_body_file_conflict() {
    let result = run_plain(&[
        "api",
        "call",
        KEY_PATCH,
        "--body",
        "{}",
        "--body-file",
        "x.json",
    ]);
    assert_eq!(result.code, 64);
    assert!(result.err.contains("cannot be used with"), "{}", result.err);
}

#[test]
fn invalid_inline_body_is_a_usage_error() {
    let result = run_plain(&["api", "call", KEY_PATCH, "--body", "{nope"]);
    assert_eq!(result.code, 64);
}

#[test]
fn api_without_subcommand_prints_help() {
    let result = run_plain(&["api"]);
    let shown = format!("{}{}", result.out(), result.err);
    assert!(shown.contains("list"), "{shown}");
    assert!(shown.contains("describe"));
    assert!(shown.contains("call"));
}

// --------------------------------------------------------- overlays

const PATCHED_READS: &[&str] = &[
    "GET badges/v1/badges/{badgeId}",
    "GET badges/v1/universes/{universeId}/badges",
    "GET games/v2/games/{universeId}/media",
    "GET thumbnails/v1/games/icons",
    "GET thumbnails/v1/games/multiget/thumbnails",
    "GET thumbnails/v1/developer-products/icons",
    "GET badges/v1/badges/metadata",
    "GET badges/v1/universes/{universeId}/free-badges-quota",
];

struct PatchDirectory(std::path::PathBuf);

impl PatchDirectory {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = scratch(&format!(
            "patches-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Outcome {
        exec_with_patches(args, FakeTransport::new(), &no_credentials, Some(&self.0))
    }
}

impl Drop for PatchDirectory {
    fn drop(&mut self) {
        let base =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch");
        if self.0.starts_with(base) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn list_public_contains_every_builtin_correction() {
    let result = run_plain(&["api", "list", "--auth", "public", "--json"]);
    assert_eq!(result.code, 0, "{}", result.err);
    let operations: Vec<Value> = serde_json::from_str(&result.out()).unwrap();
    for id in PATCHED_READS {
        assert!(
            operations.iter().any(|operation| operation["id"] == *id),
            "{id}"
        );
    }
    let before = Spec::embedded().unwrap();
    let previous_count = before
        .operations()
        .filter(|operation| {
            !operation
                .transports
                .iter()
                .any(|transport| transport.auth.api_key)
                && operation
                    .transports
                    .iter()
                    .any(|transport| transport.auth.is_public())
        })
        .count();
    // The document's own public operations, and the reads the built-in patches add to them. If
    // Roblox made one of those public itself, the patches would add one fewer and this fails.
    assert_eq!(operations.len(), previous_count + PATCHED_READS.len());
}

#[test]
fn describe_names_builtin_overlay_for_ids_and_alias_style_lookup() {
    for id in [PATCHED_READS[0].to_owned(), PATCHED_READS[0].to_lowercase()] {
        let result = run_plain(&["api", "describe", &id]);
        assert_eq!(result.code, 0, "{}", result.err);
        assert!(result.out().contains("patched by: public-reads (built-in)"));
        assert!(result.out().contains("auth:         public"));
        assert!(!result.out().contains("undocumented: yes"));
    }
    let result = run_plain(&["api", "describe", PATCHED_READS[0], "--json"]);
    let value: Value = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(
        value["patched_by"],
        json!([{"name": "public-reads", "origin": "built-in"}])
    );
    assert_eq!(value["undocumented"], false);
    let unchanged = run_plain(&["api", "describe", UNIVERSE]);
    assert!(!unchanged.out().contains("patched by:"));
}

#[test]
fn localization_reads_use_cookie_even_when_a_key_is_available() {
    for id in [
        "GET gameinternationalization/v1/name-description/games/{gameId}",
        "GET gameinternationalization/v1/source-language/games/{gameId}",
    ] {
        for key_available in [false, true] {
            let transport = FakeTransport::new();
            transport.push_json(200, json!({}));
            let result =
                exec_with(
                    &["api", "call", id, "-p", "gameId=5"],
                    transport,
                    &|name| match name {
                        "ROBLOX_API_KEY" if key_available => Some(KEY.to_owned()),
                        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
                        _ => None,
                    },
                );
            assert_eq!(result.code, 0, "{id}: {}", result.err);
            let requests = result.requests();
            assert_eq!(requests.len(), 1);
            assert_eq!(header(&requests[0], "x-api-key"), None);
            let expected_cookie = format!(".ROBLOSECURITY={COOKIE}");
            assert_eq!(
                header(&requests[0], "cookie"),
                Some(expected_cookie.as_str())
            );
        }
    }
}

#[test]
fn describe_shows_project_provenance_and_undocumented_marker() {
    let directory = PatchDirectory::new();
    directory.write("custom.yml", "rbx-web-patch: {reason: Local correction}\noperations:\n  'GET badges/v1/badges/{badgeId}': {summary: Local summary}\nspec:\n  paths:\n    /v1/rbx-web-example:\n      get:\n        operationId: RbxWebExample\n        servers: [{url: https://badges.roblox.com}]\n        security: []\n        x-rbx-web-source: undocumented");
    let result = directory.run(&["api", "describe", "RbxWebExample"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("patched by: custom (project)"));
    assert!(result.out().contains("undocumented: yes"));
    let result = directory.run(&["api", "describe", PATCHED_READS[0]]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out()
            .contains("patched by: public-reads (built-in), custom (project)")
    );
    assert!(result.out().contains("Local summary"));
    let result = directory.run(&["api", "describe", "RbxWebExample", "--json"]);
    let value: Value = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(value["undocumented"], true);
    assert_eq!(
        value["patched_by"],
        json!([{"name": "custom", "origin": "project"}])
    );
    let result = directory.run(&["api", "list", "--auth", "public"]);
    assert!(result.out().contains("GET badges/v1/rbx-web-example"));
}

#[test]
fn patched_public_call_dry_run_needs_no_credentials() {
    let result = exec_with(
        &[
            "api",
            "call",
            PATCHED_READS[0],
            "-p",
            "badgeId=1",
            "--dry-run",
        ],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("credential: none"));
    assert!(result.requests().is_empty());
}

// ---- a warning that is about a resource and no field

#[test]
fn a_warning_that_names_no_field_prints_without_an_empty_property() {
    let mut warnings = rbx_web::lenient::Warnings::new();
    warnings.push(rbx_web::lenient::Warning {
        context: "experiments.expB".to_owned(),
        pointer: String::new(),
        expected: "the resource to be there to remove".to_owned(),
        found: "it was already gone (Roblox's read of it answered 404)".to_owned(),
    });
    warnings.push(rbx_web::lenient::Warning {
        context: "GET badges/v1/badges/{badgeId}".to_owned(),
        pointer: "/enabled".to_owned(),
        expected: "boolean".to_owned(),
        found: "missing".to_owned(),
    });
    let mut err: Vec<u8> = Vec::new();
    crate::api::print_warnings(&warnings, &mut err);
    let text = String::from_utf8(err).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "warning: experiments.expB: expected the resource to be there to remove, found it was already gone (Roblox's read of it answered 404)",
            "warning: GET badges/v1/badges/{badgeId}: /enabled: expected boolean, found missing",
        ]
    );
}

// --------------------------------------------- version, usage, spec, patch

#[test]
fn version_names_the_package_and_the_pinned_commit() {
    let result = run_plain(&["--version"]);
    assert_eq!(result.code, 0);
    let pin: Value = serde_json::from_str(rbx_web::PIN).unwrap();
    let short: String = pin["commit"].as_str().unwrap().chars().take(10).collect();
    assert_eq!(
        result.out(),
        format!(
            "rbx-web {}\nspec: Roblox/creator-docs {short} (CC-BY-4.0, \u{a9} Roblox Corporation)\n",
            env!("CARGO_PKG_VERSION")
        )
    );
}

#[test]
fn a_mistyped_flag_exits_64_and_help_exits_0() {
    for command in [
        &["api", "list"][..],
        &["auth", "status"],
        &["spec", "status"],
        &["patch", "check"],
        &["badge", "list"],
    ] {
        let with = |flag| [command, &[flag]].concat();
        let result = run_plain(&with("--no-such-flag"));
        assert_eq!(result.code, EXIT_USAGE, "{command:?}: {}", result.err);
        assert!(result.requests().is_empty());
        assert_eq!(run_plain(&with("--help")).code, 0, "{command:?}");
    }
    assert_eq!(run_plain(&["no-such-noun"]).code, EXIT_USAGE);
    assert_eq!(run_plain(&["badge"]).code, EXIT_USAGE);
    assert_eq!(run_plain(&[]).code, EXIT_USAGE);
}

#[test]
fn spec_status_counts_the_document_and_its_patches() {
    let result = run_plain(&["spec", "status", "--json"]);
    let value: Value = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(value["operations"], json!(document_operations()));
    let builtin = rbx_web::overlay::builtin().unwrap().len();
    assert_eq!(value["patches"], json!({"builtin": builtin, "project": 0}));
    let shown = run_plain(&["spec", "status"]).out();
    assert!(
        shown.contains(&format!("{builtin} built-in, 0 project")),
        "{shown}"
    );
}

#[test]
fn patch_check_exits_1_only_for_a_patch_that_changes_nothing() {
    let result = run_plain(&["patch", "check"]);
    assert_eq!(result.code, 0, "{}", result.out());
    assert_eq!(
        result.out().lines().count(),
        rbx_web::overlay::builtin().unwrap().len()
    );
    assert!(result.out().contains("public-reads (built-in): active - "));
    let directory = PatchDirectory::new();
    directory.write("old.yml", "rbx-web-patch: {reason: Already public}\noperations:\n  'GET badges/v1/badges/{badgeId}': {security: []}");
    let result = directory.run(&["patch", "check"]);
    assert_eq!(result.code, 1);
    assert!(
        result
            .out()
            .contains("old (project): stale - Already public")
    );
}

#[test]
fn a_broken_patch_or_a_missing_folder_stops_a_command_before_it_sends_anything() {
    let directory = PatchDirectory::new();
    directory.write(
        "broken.yaml",
        "rbx-web-patch: {reason: broken}\noperations:\n  'GET badges/v1/missing-operation': {}",
    );
    for args in [
        &["api", "list"][..],
        &["api", "call", UNIVERSE, "-p", "universeId=5"],
        &["experience", "view", "-u", "5"],
        &["patch", "check"],
    ] {
        let result = directory.run(args);
        assert_eq!(result.code, 1, "{args:?}");
        assert!(result.err.contains("broken.yaml"), "{}", result.err);
        assert!(result.out.is_empty() && result.requests().is_empty());
    }
    let result = run_plain(&["api", "list", "--patches", "no/such/folder"]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("is not a folder"), "{}", result.err);
}

// ------------------------------------------------------- credentials

#[test]
fn a_rollout_projects_key_is_used_when_ours_is_not_set() {
    for (ours, expected) in [
        (None, "theirs"),
        (Some(" "), "theirs"),
        (Some("ours"), "ours"),
    ] {
        let transport = FakeTransport::new();
        transport.push_json(200, json!({}));
        let result = exec_with(
            &["experience", "view", "-u", "5"],
            transport,
            &|name| match name {
                "ROBLOX_API_KEY" => ours.map(str::to_owned),
                "ROLLOUT_API_KEY" => Some("theirs".to_owned()),
                _ => None,
            },
        );
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(header(&result.requests()[0], "x-api-key"), Some(expected));
    }
}

#[test]
fn auth_status_tries_each_credential_and_shows_no_account() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"displayName": "PrivateGame"}));
    transport.push_json(401, json!({"message": format!("{KEY} {COOKIE}")}));
    let result = exec(&["auth", "status", "-u", "5"], transport);
    assert_eq!(result.code, 1);
    assert_eq!(
        result.out(),
        "API key  ok      experience 5 is readable\ncookie   failed  cookie is not valid or has expired (HTTP 401)\n"
    );
    assert!(
        result
            .requests()
            .iter()
            .all(|r| r.method == rbx_web::http::Method::Get)
    );
}

#[test]
fn auth_status_says_what_it_did_not_try() {
    let result = exec_with(&["auth", "status"], FakeTransport::new(), &no_credentials);
    assert_eq!(result.code, 0);
    assert!(result.out().contains("ROBLOX_API_KEY is not set"));
    assert!(result.out().contains("ROBLOSECURITY is not set"));
    let result = run_plain(&["auth", "status", "--offline", "--json"]);
    assert_eq!(result.code, 0);
    assert_eq!(
        result.out().matches("set, not tried (--offline)").count(),
        2
    );
    assert!(result.requests().is_empty());
    // A key cannot be tried without an experience to try it on.
    let key_only = |name: &str| (name == "ROBLOX_API_KEY").then(|| KEY.to_owned());
    let result = exec_with(&["auth", "status"], FakeTransport::new(), &key_only);
    assert!(
        result.out().contains("pass --universe ID"),
        "{}",
        result.out()
    );
    assert!(result.requests().is_empty());
}

#[test]
fn auth_scopes_lists_what_a_key_needs() {
    let result = run_plain(&[
        "auth",
        "scopes",
        UNIVERSE,
        COOKIE_ONLY,
        "Cloud_UpdateUniverse",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("universe:write"), "{}", result.out());
    assert!(result.err.contains("takes no API key"), "{}", result.err);
    assert_eq!(run_plain(&["auth", "scopes", "nope"]).code, 1);
}

// ----------------------------------------------- api: pages and forms

#[test]
fn paginate_reads_every_page_as_one_answer() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"data": [{"id": 1}], "nextPageCursor": "n"}));
    transport.push_json(200, json!({"data": [{"id": 2}], "nextPageCursor": null}));
    let id = "GET badges/v1/universes/{universeId}/badges";
    let result = exec(
        &["api", "call", id, "-p", "universeId=5", "--paginate"],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(value["data"], json!([{"id": 1}, {"id": 2}]));
    assert_eq!(result.requests().len(), 2);
    assert!(result.requests()[1].url.contains("cursor=n"));
    let result = run_plain(&["api", "call", KEY_PATCH, "-p", "id=7", "--paginate"]);
    assert_eq!(result.code, 1);
    assert!(result.requests().is_empty());
}

fn form(request: &HttpRequest) -> String {
    match &request.body {
        Some(Body::Bytes { content_type, data }) if content_type.starts_with("multipart/") => {
            String::from_utf8_lossy(data).into_owned()
        }
        other => panic!("not a form: {other:?}"),
    }
}

#[test]
fn a_form_is_sent_from_fields_and_files() {
    let icon = scratch("form-icon.png");
    std::fs::write(&icon, "PIXELS").unwrap();
    let file = format!("Files={}", icon.display());
    let id = "POST publish/v1/badges/{badgeId}/icon";
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(
        &[
            "api",
            "call",
            id,
            "-p",
            "badgeId=1",
            "--form",
            "a=b=c",
            "--form-file",
            &file,
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let sent = form(&result.requests()[0]);
    assert!(
        sent.contains("name=\"a\"") && sent.contains("b=c"),
        "{sent}"
    );
    assert!(
        sent.contains("form-icon.png") && sent.contains("image/png") && sent.contains("PIXELS")
    );
    let both = run_plain(&["api", "call", id, "--form", "a=b", "--body", "{}"]);
    assert_eq!(both.code, EXIT_USAGE);
}

// -------------------------------------------------------------- nouns

#[test]
fn a_list_is_a_table_that_reads_pages_up_to_its_limit() {
    let pages = |transport: &FakeTransport| {
        transport.push_json(
            200,
            json!({"data": [
            {"id": 1, "name": "First\nbadge", "enabled": true, "statistics": {"awardedCount": 9}},
            {"id": 22, "name": "B", "enabled": false},
        ], "nextPageCursor": "n"}),
        );
        transport.push_json(
            200,
            json!({"data": [{"id": 3, "name": "C", "enabled": true}], "nextPageCursor": null}),
        );
    };
    let transport = FakeTransport::new();
    pages(&transport);
    let result = exec(&["badge", "list", "-u", "5"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out(),
        "ID  NAME         ENABLED  AWARDED\n1   First badge  true     9\n22  B            false    -\n3   C            true     -\n"
    );

    // Enough rows on the first page: the second is not asked for, and the list says it was cut.
    let transport = FakeTransport::new();
    pages(&transport);
    let result = exec(&["badge", "list", "-u", "5", "--limit", "1"], transport);
    assert_eq!(result.requests().len(), 1);
    assert_eq!(result.out().lines().count(), 2);
    assert!(result.err.contains("showing the first 1"), "{}", result.err);
}

#[test]
fn a_list_in_another_shape_is_shown_whole_and_said_to_be() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"badges": [1]}));
    let result = exec(&["badge", "list", "-u", "5"], transport);
    assert_eq!(result.code, 0);
    assert!(result.out().contains("\"badges\""));
    assert!(
        result.err.contains("expected a list at `/data`"),
        "{}",
        result.err
    );
}

#[test]
fn the_experience_comes_from_the_flag_then_the_variable() {
    let env = |name: &str| match name {
        "ROBLOX_UNIVERSE_ID" => Some("77".to_owned()),
        other => lookup(other),
    };
    for (args, expected) in [
        (&["experience", "view"][..], "/universes/77"),
        (&["experience", "view", "-u", "5"], "/universes/5"),
    ] {
        let transport = FakeTransport::new();
        transport.push_json(200, json!({"displayName": "G"}));
        let result = exec_with(args, transport, &env);
        assert!(result.requests()[0].url.ends_with(expected));
        assert!(
            result.out().starts_with("name:          G\n"),
            "{}",
            result.out()
        );
    }
    let result = run_plain(&["experience", "view"]);
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("pass --universe ID or set ROBLOX_UNIVERSE_ID")
    );
    let bad = |name: &str| (name == "ROBLOX_UNIVERSE_ID").then(|| "../5".to_owned());
    let result = exec_with(&["experience", "view"], FakeTransport::new(), &bad);
    assert_eq!(result.code, 1);
    assert!(result.requests().is_empty());
}

#[test]
fn an_update_sends_only_what_was_given_and_names_it_in_the_mask() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"displayName": "New"}));
    let args = [
        "place",
        "update",
        "-u",
        "5",
        "-p",
        "6",
        "--name",
        "New",
        "--server-size",
        "20",
    ];
    let result = exec(&args, transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let request = &result.requests()[0];
    assert_eq!(
        request.body,
        Some(Body::Json(json!({"displayName": "New", "serverSize": 20})))
    );
    assert!(
        request
            .url
            .ends_with("/universes/5/places/6?updateMask=displayName%2CserverSize")
            || request
                .url
                .ends_with("/universes/5/places/6?updateMask=displayName,serverSize"),
        "{}",
        request.url
    );
    let result = run_plain(&["place", "update", "-u", "5", "-p", "6"]);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("nothing to change; give one of --name"),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

#[test]
fn publishing_sends_the_file_as_what_it_is() {
    for (name, content_type) in [
        ("game.rbxl", "application/octet-stream"),
        ("game.rbxlx", "application/xml"),
    ] {
        let path = scratch(name);
        std::fs::write(&path, "PLACE").unwrap();
        let transport = FakeTransport::new();
        transport.push_json(200, json!({"versionNumber": 12}));
        let file = path.to_str().unwrap();
        let result = exec(&["place", "publish", file, "-u", "5", "-p", "6"], transport);
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(result.out(), "version: 12\n");
        let request = &result.requests()[0];
        assert!(
            request.url.ends_with("versionType=Published"),
            "{}",
            request.url
        );
        assert_eq!(
            request.body,
            Some(Body::Bytes {
                content_type: content_type.to_owned(),
                data: b"PLACE".to_vec()
            })
        );
    }
}

fn upload(owner: &[&str], transport: FakeTransport) -> Outcome {
    let path = scratch("upload.png");
    std::fs::write(&path, "PIXELS").unwrap();
    let file = path.to_str().unwrap().to_owned();
    let mut args = vec!["asset", "upload", &file, "--type", "Image", "--name", "N"];
    args.extend(owner);
    exec(&args, transport)
}

#[test]
fn an_upload_expects_to_cost_nothing_and_waits_until_it_is_done() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"operationId": "op-1", "done": false}));
    transport.push_json(200, json!({"operationId": "op-1", "done": false}));
    transport.push_json(
        200,
        json!({"done": true, "response": {"assetId": "99", "displayName": "N"}}),
    );
    let result = upload(&["--group", "8"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out(), "id:   99\nname: N\n");
    let requests = result.requests();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].url.ends_with("/operations/op-1"));
    let sent = form(&requests[0]);
    let json = sent.lines().find(|line| line.starts_with('{')).unwrap();
    let request: Value = serde_json::from_str(json).unwrap();
    assert_eq!(
        request,
        json!({
            "creationContext": {"expectedPrice": 0, "creator": {"groupId": "8"}},
            "assetType": "Image", "displayName": "N", "description": "",
        })
    );
}

#[test]
fn an_upload_that_fails_or_never_ends_is_an_error() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"operationId": "op-1"}));
    transport.push_json(
        200,
        json!({"done": true, "error": {"message": "Not that image"}}),
    );
    let result = upload(&["--user", "8"], transport);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("Roblox refused it: Not that image"),
        "{}",
        result.err
    );

    let transport = FakeTransport::new();
    for _ in 0..200 {
        transport.push_json(200, json!({"operationId": "op-1", "done": false}));
    }
    let result = upload(&["--user", "8"], transport);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("not done after 120 seconds"),
        "{}",
        result.err
    );

    // One owner, not none and not two.
    for owner in [&[][..], &["--user", "1", "--group", "2"]] {
        assert_eq!(upload(owner, FakeTransport::new()).code, EXIT_USAGE);
    }
}

#[test]
fn what_loses_something_needs_yes() {
    for args in [
        &["datastore", "delete", "S", "K", "-u", "5"][..],
        &["experience", "restart-servers", "-u", "5"],
    ] {
        let result = run_plain(args);
        assert_eq!(result.code, 1);
        assert!(result.err.contains("pass --yes"), "{}", result.err);
        assert!(result.requests().is_empty());
        let transport = FakeTransport::new();
        transport.push_json(200, json!({}));
        let result = exec(&[args, &["--yes"]].concat(), transport);
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(result.requests().len(), 1);
    }
}

#[test]
fn a_noun_can_be_run_dry_and_key_only() {
    let result = run_plain(&[
        "datastore",
        "set",
        "S",
        "K",
        "{\"coins\": 5}",
        "-u",
        "5",
        "--dry-run",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out().starts_with(
            "PATCH https://apis.roblox.com/cloud/v2/universes/5/data-stores/S/entries/K"
        )
    );
    assert!(result.out().contains("\"coins\": 5"));
    assert!(!result.out().contains(KEY));
    let cookie = |name: &str| (name == "ROBLOSECURITY").then(|| COOKIE.to_owned());
    let result = exec_with(
        &["event", "list", "-u", "5", "--key-only"],
        FakeTransport::new(),
        &cookie,
    );
    assert_eq!(result.code, 1, "{}", result.out());
    assert!(result.err.contains("set ROBLOX_API_KEY"), "{}", result.err);
    assert!(result.requests().is_empty());

    // A list anyone may read is still read, and without the cookie.
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"data": []}));
    let args = ["place", "list", "-u", "5", "--key-only"];
    let result = exec_with(&args, transport, &cookie);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(header(&result.requests()[0], "cookie"), None);
}
