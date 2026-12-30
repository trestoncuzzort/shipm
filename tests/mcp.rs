//! `shipm mcp`, started as a child process and spoken to as a client would.
//! The message shapes are those of the Model Context Protocol, revisions
//! 2026-07-28 and 2025-11-25. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use shipm::harness::Bounds;
use shipm::mcp;
use shipm::model::{InputValue, Outcome};
use shipm::receipt::{FunctionReceipt, FunctionRef, Parameter, Receipt, Tools, UncheckedFile, LIMITS, SCHEMA};

use common::{pair_repo, SHIPM};

fn case(name: &str) -> tempfile::TempDir {
    pair_repo(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/cases").join(name))
}

fn server() -> Command {
    let mut cmd = Command::new(SHIPM);
    cmd.arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

/// Sends `lines`, closes the server's input, and returns every message it
/// wrote. Each line of its output must be one, and it must exit with 0.
fn session_with(cmd: &mut Command, lines: &[String]) -> Vec<Value> {
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all((lines.join("\n") + "\n").as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let messages: Vec<Value> =
        String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).expect(l)).collect();
    assert!(messages.iter().all(|m| m["jsonrpc"] == "2.0"), "{messages:#?}");
    messages
}

fn session(lines: &[String]) -> Vec<Value> {
    session_with(&mut server(), lines)
}

/// A request of revision 2026-07-28, which says so itself.
fn request(id: u32, method: &str, params: Value) -> String {
    let mut params = params;
    params["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2026-07-28");
    params["_meta"]["io.modelcontextprotocol/clientCapabilities"] = json!({});
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

fn call(id: u32, arguments: Value) -> String {
    request(id, "tools/call", json!({ "name": "check", "arguments": arguments }))
}

/// The text of a tool result, and whether it is an error.
fn said(message: &Value) -> (&str, bool) {
    let result = &message["result"];
    assert_eq!(result["content"].as_array().map(Vec::len), Some(1), "{message:#}");
    assert_eq!(result["content"][0]["type"], "text");
    (result["content"][0]["text"].as_str().unwrap(), result["isError"].as_bool().unwrap())
}

#[test]
fn the_initialize_handshake() {
    // Over an open pipe: each answer must arrive while the client waits.
    let mut child = server().spawn().unwrap();
    let mut to = child.stdin.take().unwrap();
    let mut from = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut ask = |message: Value| -> Value {
        writeln!(to, "{message}").unwrap();
        serde_json::from_str(&from.next().unwrap().unwrap()).unwrap()
    };
    let initialize = |id: u32, version: &str| {
        json!({ "jsonrpc": "2.0", "id": id, "method": "initialize", "params": {
            "protocolVersion": version, "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } })
    };

    let answer = ask(initialize(1, "2025-06-18"));
    assert_eq!(answer["id"], 1);
    let result = &answer["result"];
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert_eq!(result["capabilities"], json!({ "tools": {} }));
    assert_eq!(result["serverInfo"]["name"], "shipm");
    // A revision it does not speak is answered with the newest it does.
    assert_eq!(ask(initialize(2, "2024-11-05"))["result"]["protocolVersion"], "2025-11-25");

    // The notification gets no answer: the next line answers the ping.
    let ping = "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":\"p\",\"method\":\"ping\"}";
    writeln!(to, "{ping}").unwrap();
    let pong: Value = serde_json::from_str(&from.next().unwrap().unwrap()).unwrap();
    assert_eq!(pong, json!({ "jsonrpc": "2.0", "id": "p", "result": {} }));

    // From here on requests need not name a version.
    writeln!(to, "{}", json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).unwrap();
    let list: Value = serde_json::from_str(&from.next().unwrap().unwrap()).unwrap();
    assert_eq!(list["result"]["tools"][0]["name"], "check");

    drop(to);
    assert!(from.next().is_none());
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn each_request_can_name_its_version() {
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string();
    let future = list.replace("}", r#","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}}}"#);
    let answers = session(&[request(1, "server/discover", json!({})), list, future]);

    let discovered = &answers[0]["result"];
    assert_eq!(discovered["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(discovered["capabilities"], json!({ "tools": {} }));
    assert_eq!(discovered["resultType"], "complete");
    assert_eq!(discovered["cacheScope"], "public");
    assert!(discovered["ttlMs"].is_u64());
    assert_eq!(discovered["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "shipm");

    // Neither a version nor an initialize before it.
    assert_eq!(answers[1]["error"]["code"], -32602);
    assert_eq!(answers[2]["error"]["code"], -32022);
    assert_eq!(answers[2]["error"]["data"], json!({ "supported": ["2026-07-28"], "requested": "2099-01-01" }));
}

#[test]
fn one_tool_that_only_checks() {
    let answers = session(&[request(1, "tools/list", json!({}))]);
    let tools = answers[0]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "check");
    let schema = &tools[0]["inputSchema"];
    assert_eq!(schema["required"], json!(["range"]));
    assert_eq!(schema["additionalProperties"], false);
    // No argument names a program to run or a place to write. One that does
    // must not be added here without a new look at the trust boundary.
    let mut names: Vec<&str> = schema["properties"].as_object().unwrap().keys().map(String::as_str).collect();
    names.sort();
    let expected = [
        "buf_len",
        "cflags",
        "compile_commands",
        "file",
        "function",
        "max_calls",
        "range",
        "repo",
        "run_cap",
        "time_cap",
        "unwind",
    ];
    assert_eq!(names, expected);
}

#[test]
fn a_new_crash_is_reported_with_its_input() {
    let dir = case("removed_bounds_check");
    let mut check = json!({ "name": "check", "arguments": {
        "range": "HEAD~1..HEAD", "repo": dir.path().join("repo"), "cflags": "" } });
    check["_meta"]["progressToken"] = json!("t");
    let answers = session(&[request(1, "tools/call", check)]);
    assert_eq!(answers.len(), 2, "{answers:#?}");
    assert_eq!(answers[0]["method"], "notifications/progress");
    assert_eq!(answers[0]["params"]["progressToken"], "t");
    assert_eq!(answers[0]["params"]["message"], "src/case.c: get_or_default: new_crash");

    assert_eq!(answers[1]["result"]["resultType"], "complete");
    let (text, failed) = said(&answers[1]);
    assert!(!failed);
    assert!(text.lines().next().unwrap().ends_with(": 1 new_crash."), "{text}");
    assert!(text.contains("- `get_or_default` in `src/case.c`: the new version fails `AddressSanitizer"), "{text}");
    assert!(text.contains("\n- `i = "), "{text}");
}

#[test]
fn same_comes_with_its_bounds_and_limits() {
    let dir = case("refactor_same");
    // Relative to the repository, wherever the server was started.
    let file = dir.path().join("repo/src/case.c");
    let db = json!([{ "directory": dir.path().join("repo"), "file": file, "arguments": ["gcc", "-c", file] }]);
    fs::create_dir(dir.path().join("repo/build")).unwrap();
    fs::write(dir.path().join("repo/build/compile_commands.json"), db.to_string()).unwrap();
    let repo = dir.path().join("repo");
    let answers = session(&[
        call(1, json!({ "range": "HEAD~1..HEAD", "repo": repo, "compile_commands": "build/compile_commands.json" })),
        call(2, json!({ "range": "HEAD~1..HEAD", "repo": repo })),
    ]);
    let (text, failed) = said(&answers[0]);
    assert!(!failed);
    assert!(text.lines().next().unwrap().ends_with(": 1 same."), "{text}");
    assert!(text.contains("loops unwound up to 17 times, 8 elements behind each pointer parameter"), "{text}");
    for limit in LIMITS {
        assert!(text.replace('`', "").contains(limit), "no {limit} in {text}");
    }
    // With no flags nothing is decided, and the agent is told what to add.
    let (text, failed) = said(&answers[1]);
    assert!(!failed);
    assert!(text.lines().next().unwrap().ends_with(": 1 unknown."), "{text}");
    assert!(text.contains("call `check` again with `compile_commands` or `cflags`"), "{text}");
}

#[test]
fn one_function_can_be_asked_for() {
    let dir = case("removed_bounds_check");
    let ask = |id, function: &str| {
        let repo = dir.path().join("repo");
        call(
            id,
            json!({ "range": "HEAD~1..HEAD", "repo": repo, "cflags": "", "file": "src/case.c", "function": function }),
        )
    };
    let answers = session(&[ask(1, "get_or_default"), ask(2, "get_or_defualt")]);
    let (text, failed) = said(&answers[0]);
    assert!(!failed);
    assert!(text.starts_with("Only `get_or_default` in `src/case.c` was checked."), "{text}");
    assert!(text.contains(": 1 new_crash."), "{text}");
    // A name that matches nothing must not read as "nothing changed".
    let (text, failed) = said(&answers[1]);
    assert!(failed);
    assert!(text.contains("the range changes no function get_or_defualt in src/case.c"), "{text}");
}

#[test]
fn a_check_that_cannot_run_is_a_tool_error_and_the_server_goes_on() {
    let dir = case("refactor_same");
    let repo = dir.path().join("repo");
    let wrong = [
        (json!({ "range": "HEAD", "repo": repo }), "the range must be BASE..HEAD, not HEAD"),
        (json!({ "range": "nosuch..HEAD", "repo": repo }), "unknown revision nosuch"),
        (json!({ "range": "--all..HEAD", "repo": repo }), "a revision cannot start with -"),
        (json!({ "range": "HEAD~1..HEAD", "repo": dir.path().join("none") }), "is not inside a git repository"),
        (json!({ "range": "HEAD~1..HEAD", "repo": repo, "compile_commands": "none.json" }), "none.json"),
        (json!({ "range": "HEAD~1..HEAD", "repo": repo, "cflags": "-DX @/etc/passwd" }), "not a file of them"),
        (json!({ "range": "HEAD~1..HEAD", "repo": repo, "function": "f" }), "`file` and `function` go together"),
        (json!({ "range": "HEAD~1..HEAD", "repo": repo, "unwind": 0 }), "expected a nonzero u32"),
        (json!({ "range": "HEAD~1..HEAD", "repo": repo, "cc": "/bin/sh" }), "unknown field `cc`"),
        (json!({ "repo": repo }), "missing field `range`"),
    ];
    let mut lines: Vec<String> =
        wrong.iter().zip(1..).map(|((arguments, _), id)| call(id, arguments.clone())).collect();
    lines.push(call(99, json!({ "range": "HEAD~1..HEAD", "repo": repo, "cflags": "" })));
    let answers = session(&lines);
    assert_eq!(answers.len(), wrong.len() + 1);
    for ((arguments, want), answer) in wrong.iter().zip(&answers) {
        let (text, failed) = said(answer);
        assert!(failed, "{arguments}: {text}");
        assert!(text.starts_with("The check did not run: ") && text.contains(want), "{arguments}: {text}");
    }
    assert!(!said(answers.last().unwrap()).1);
}

#[test]
fn a_missing_tool_is_a_tool_error() {
    let answers = session_with(server().env("PATH", "/nonexistent"), &[call(1, json!({ "range": "HEAD~1..HEAD" }))]);
    let (text, failed) = said(&answers[0]);
    assert!(failed);
    assert!(text.contains("cbmc not found on PATH"), "{text}");
}

#[test]
fn malformed_messages_and_unknown_methods_get_the_protocols_errors() {
    let bad = [
        ("{\"jsonrpc\": \"2.0\", \"id\": 1", -32700, Value::Null),
        ("[{\"jsonrpc\": \"2.0\", \"id\": 1, \"method\": \"ping\"}]", -32600, Value::Null),
        ("{\"jsonrpc\": \"2.0\", \"id\": null, \"method\": \"ping\"}", -32600, Value::Null),
        ("{\"id\": 2, \"method\": \"ping\"}", -32600, json!(2)),
        ("{\"jsonrpc\": \"2.0\", \"id\": 3}", -32600, json!(3)),
        ("{\"jsonrpc\": \"2.0\", \"id\": 4, \"method\": \"ping\", \"params\": []}", -32602, json!(4)),
    ];
    let mut lines: Vec<String> = bad.iter().map(|(line, ..)| line.to_string()).collect();
    lines.push(request(5, "resources/list", json!({})));
    lines.push(request(6, "tools/call", json!({ "name": "shell", "arguments": {} })));
    lines.push(request(7, "tools/call", json!({ "name": "check", "arguments": "HEAD~1..HEAD" })));
    // Not requests: neither gets an answer.
    lines.push(json!({ "jsonrpc": "2.0", "method": "notifications/nosuch" }).to_string());
    lines.push(json!({ "jsonrpc": "2.0", "id": 8, "result": {} }).to_string());
    lines.push(json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" }).to_string());
    let answers = session(&lines);
    assert_eq!(answers.len(), bad.len() + 4, "{answers:#?}");
    for ((line, code, id), answer) in bad.iter().zip(&answers) {
        assert_eq!(answer["error"]["code"], *code, "{line}: {answer}");
        assert_eq!(answer["id"], *id, "{line}: {answer}");
        // Where the id could not be read it is left out, not null.
        assert_eq!(answer.get("id").is_none(), id.is_null(), "{line}: {answer}");
    }
    let rest = &answers[bad.len()..];
    assert_eq!((&rest[0]["id"], &rest[0]["error"]["code"]), (&json!(5), &json!(-32601)));
    assert_eq!((&rest[1]["id"], &rest[1]["error"]["code"]), (&json!(6), &json!(-32602)));
    assert_eq!((&rest[2]["id"], &rest[2]["error"]["code"]), (&json!(7), &json!(-32602)));
    assert_eq!(rest[3], json!({ "jsonrpc": "2.0", "id": 9, "result": {} }));
}

#[test]
fn a_subscription_is_acknowledged_and_ended() {
    let listen = |id| request(id, "subscriptions/listen", json!({ "notifications": { "toolsListChanged": true } }));
    let cancel = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1 } });
    let messages = session(&[listen(1), listen(2), cancel.to_string()]);
    assert_eq!(messages.len(), 3, "{messages:#?}");
    for (message, id) in messages.iter().zip([1, 2]) {
        assert_eq!(message["method"], "notifications/subscriptions/acknowledged");
        assert_eq!(message["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"], id);
        // It never changes its tools, so it agrees to no notification.
        assert_eq!(message["params"]["notifications"], json!({}));
    }
    // The cancelled one gets no result.
    assert_eq!(messages[2]["id"], 2);
    assert_eq!(messages[2]["result"]["_meta"]["io.modelcontextprotocol/subscriptionId"], 2);
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_check_leaves_nothing_behind_and_runs_no_hook() {
    let dir = case("removed_bounds_check");
    let (repo, tmp, mark) = (dir.path().join("repo"), dir.path().join("tmp"), dir.path().join("hook-ran"));
    fs::create_dir(&tmp).unwrap();
    let hook = repo.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

    let lines = [call(1, json!({ "range": "HEAD~1..HEAD", "cflags": "" }))];
    let answers = session_with(server().env("TMPDIR", &tmp).current_dir(&repo), &lines);
    assert!(said(&answers[0]).0.contains("1 new_crash"), "{answers:#?}");
    let left = |dir: &Path| fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect::<Vec<PathBuf>>();
    assert_eq!(left(&tmp), Vec::<PathBuf>::new());
    assert_eq!(git(&repo, &["status", "--porcelain", "--ignored"]), "");
    assert_eq!(git(&repo, &["worktree", "list"]).lines().count(), 1);
    assert!(!mark.exists(), "the repository's post-checkout hook ran");
}

#[test]
fn a_check_never_makes_git_fetch() {
    // A partial clone lacks the old file, and git would fetch it on demand.
    let dir = case("removed_bounds_check");
    let (origin, clone) = (dir.path().join("repo"), dir.path().join("clone"));
    git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    git(&origin, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let url = format!("file://{}", origin.display());
    git(dir.path(), &["clone", "-q", "--filter=blob:none", &url, clone.to_str().unwrap()]);
    let missing = || git(&clone, &["rev-list", "--objects", "--all", "--missing=print"]).contains("\n?");
    assert!(missing(), "the clone lacks nothing, so this test shows nothing");

    let answers = session(&[call(1, json!({ "range": "HEAD~1..HEAD", "repo": clone, "cflags": "" }))]);
    let (text, failed) = said(&answers[0]);
    // The file git could not read is named with git's reason, and the check itself ends well.
    assert!(!failed, "{text}");
    assert!(text.contains("1 file not fully checked"), "{text}");
    assert!(text.contains("transport 'file' not allowed"), "{text}");
    assert!(missing());
}

fn receipt(functions: Vec<FunctionReceipt>) -> Receipt {
    Receipt {
        schema: SCHEMA.into(),
        base: "a".repeat(40),
        head: "b".repeat(40),
        tools: Tools { shipm: "0.1.0".into(), cbmc: "6.11.0".into(), cc: "gcc 13".into() },
        bounds: Bounds::default(),
        limits: LIMITS.iter().map(|l| l.to_string()).collect(),
        functions,
        added: vec![],
        removed: vec![],
        unchecked_headers: vec![],
        unchecked_files: vec![],
    }
}

fn function(name: String, outcome: Outcome) -> FunctionReceipt {
    FunctionReceipt {
        path: "src/a.c".into(),
        name,
        return_type: "int".into(),
        return_base_type: String::new(),
        parameters: vec![Parameter { name: "p".into(), c_type: "char *".into(), base_type: String::new() }],
        globals: vec![],
        outcome,
        harness_sha256: None,
        stand_ins: vec![],
        stand_in_types: Default::default(),
        library_models: vec![],
        unreached_lines: Some(vec![]),
        real_runs: None,
    }
}

#[test]
fn a_small_report_is_the_maintainers_own() {
    let r = receipt(vec![function("f".into(), Outcome::Same { bounded: true, reason: None })]);
    assert_eq!(mcp::report(&r, mcp::REPORT_BYTES), shipm::report::markdown(&r));
}

#[test]
fn a_large_report_keeps_what_is_serious_and_counts_the_rest() {
    let mut functions: Vec<FunctionReceipt> = (0..400)
        .map(|k| function(format!("same_{k:03}"), Outcome::Same { bounded: false, reason: None }))
        .chain((0..200).map(|k| {
            let reason = format!("unsupported type: struct s{k} {}", "x".repeat(5000));
            function(format!("unknown_{k:03}"), Outcome::Unknown { reason })
        }))
        .collect();
    let inputs = vec![InputValue { name: "shipm_buf_0".into(), bytes_hex: "ab".repeat(100_000) }];
    let sanitizer = "AddressSanitizer: heap-buffer-overflow".to_string();
    functions.push(function("crashes".into(), Outcome::NewCrash { inputs, sanitizer, differences: vec![] }));
    let mut r = receipt(functions);
    r.added = vec![FunctionRef { path: "src/a.c".into(), name: "fresh".into() }];
    r.unchecked_files = vec![UncheckedFile { path: "src/big.c".into(), reason: "larger than 32 MB".into() }];
    let not_c = |k| UncheckedFile { path: format!("docs/{k:04}"), reason: "not read as C".into() };
    r.unchecked_files.extend((0..3000).map(not_c));

    let text = mcp::report(&r, mcp::REPORT_BYTES);
    assert!(text.len() < mcp::REPORT_BYTES + 1000, "{} bytes", text.len());
    assert!(
        text.lines()
            .next()
            .unwrap()
            .ends_with(": 1 new_crash, 200 unknown, 400 same, 1 added; 1 file not fully checked."),
        "{text}"
    );
    assert!(text.contains("`crashes` in `src/a.c`: the new version fails"), "{text}");
    assert!(text.contains(", ... (100000 in all)`"), "{text}");
    assert!(text.contains("3000 other files changed, which shipm does not read as C: `docs/0000`"), "{text}");
    // That line stays however little fits, and keeps to the limit.
    let mut wide = r.clone();
    wide.unchecked_files.iter_mut().for_each(|f| f.path = format!("{}{}", "\u{1f600}".repeat(400), f.path));
    let text_of_wide = mcp::report(&wide, mcp::REPORT_BYTES);
    assert!(text_of_wide.len() <= mcp::REPORT_BYTES, "{} bytes", text_of_wide.len());
    assert!(text_of_wide.contains("3000 other files changed, which shipm does not read as C: "), "{text_of_wide}");
    // What is shown and what is left out add up.
    let shown = text.matches("- `unknown_").count();
    assert!(shown > 0 && shown < 200, "{shown}");
    let rest = "400 same, 1 of the files not fully checked, 1 added";
    let left_out = format!("Left out below, to keep this short: {} unknown, {rest}.", 200 - shown);
    assert!(text.contains(&left_out), "{text}");
    for limit in LIMITS {
        assert!(text.replace('`', "").contains(limit), "no {limit}");
    }
}
