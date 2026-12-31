use super::*;

const APPLICATION: &str = include_str!("../examples/offline.keel");
const CASES: &str = r#"
property "no state leaks between cases" (n in gen.int(min: -99, max: 99)) with fs, env, net, clock(10), stdout {
    let payload = text.from_int(n)
    assert fs.read_text("file") == result.text_err("file read failed")
    assert env.get("PATH") == result.text_err("environment variable not set")
    assert test.stdout() == ""
    test.file("file", payload)
    test.set_env("PATH", payload)
    assert fs.read_text("file") == env.get("PATH")
    test.set_env("PATH", "other")
    assert fs.read_text("file") == result.text_ok(text.clone(payload))
    assert fs.write_text("file", "🥝") == result.ok(4)
    assert fs.read_text("file") == result.text_ok("🥝")
    assert clock.millis() == 10
    test.advance_clock(20)
    io.println(payload)
    assert test.stdout() == text.concat(payload, "\n")
    test.reply("TCP", "storage:44", payload, result.text_ok("accepted"))
    assert tcp.exchange("storage",44,payload) == result.text_ok("accepted")
}

test "matching and failure injection" with net {
    test.reply("UDP", "abc:4", "a", result.text_err("offline"))
    test.reply("WS", "ws://a.invalid", "b", result.text_ok("echo"))
    test.post_reply("https://b.invalid", "{}", "mock", result.text_ok(http.response(202, "queued")))
    test.reply("POST", "https://c.invalid", "[]", result.text_err("timeout"))
    assert udp.exchange("abc",4,"a") == result.text_err("offline")
    assert websocket.exchange("ws://a.invalid","b") == result.text_ok("echo")
    assert http.post_json("https://b.invalid","{}","mock") == result.text_ok(http.response(202,"queued"))
    assert http.post_json_timeout("https://c.invalid","[]","",20) == result.text_err("timeout")
    assert http.post_json("x","invalid","") == result.text_err("invalid JSON")
    assert http.post_json_timeout("x","{}","",0) == result.text_err("HTTP timeout must be 1..120000 milliseconds")
}
"#;

fn both(source: &str) -> Value {
    let (program, analysis) = checked(source).unwrap();
    test_engine(
        source,
        &program,
        &analysis,
        &["--engine".into(), "both".into()],
    )
    .unwrap()
}

#[test]
fn fixtures_are_case_local_match_real_calls_and_never_require_network() {
    let source = format!("{APPLICATION}\n{CASES}");
    let result = both(&source);
    assert_eq!(result["status"], "TESTED", "{result}");
    assert_eq!(result["differential"]["status"], "TESTED");
    let (program, analysis) = checked(&source).unwrap();
    let worker = native::emit(&program, &analysis, true);
    assert!(!worker.contains("#define KEEL_CURL"));
    assert!(worker.contains("k_mock_http_get("));
    let app = native::emit(&program, &analysis, false);
    assert!(!app.contains("k_mock_http_get("));
    assert!(app.contains("#define KEEL_CURL"));
    stdlib_tests::sanitized_suite(&source);
}

#[test]
fn network_expectations_fail_closed_without_payloads() {
    let source = r#"
        test "missing" with net { http.get("https://secret.invalid") }
        test "unexpected token" with net {
            test.post_reply("url","{}","secret1",result.text_ok("secret2"))
            http.post_json("url","{}","secret3")
        }
        test "unused" with net { test.reply("GET","url","",result.text_ok("secret4")) }
        test "order" with net {
            test.reply("GET","a","",result.text_ok("x"))
            test.reply("GET","b","",result.text_ok("y"))
            http.get("b")
        }
    "#;
    let report = both(source);
    assert_eq!(report["status"], "FAILED");
    assert_eq!(report["differential"]["status"], "TESTED", "{report}");
    assert!(!report.to_string().contains("secret"));
    for (index, kind) in [
        "unexpected_network_request",
        "network_request_mismatch",
        "unused_network_reply",
        "network_request_mismatch",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(report["tests"][index]["failure"]["kind"], kind);
    }
}

#[test]
fn fixture_limits_and_permissions_are_not_a_pass() {
    for src in [
        r#"test "bad" with fs { env.get("NAME") }"#,
        r#"test "bad" with fs, env, net, stdout { process.run("cmd","[]") }"#,
        r#"fn bad() effects { fs.write } { test.file("a","b") }"#,
        r#"test "bad" { test.reply("GET","x","",result.text_ok("")) }"#,
        r#"test "bad" with clock(0), env { test.stdout() }"#,
    ] {
        rejected(src, "effect_not_allowed");
    }
    rejected(r#"test "bad" with fs, fs {}"#, "syntax");
    rejected(r#"test "bad" with real {}"#, "syntax");
    rejected(
        r#"test "bad" with net { test.reply("GET","a","","text") }"#,
        "type_mismatch",
    );
    let r = both(
        r#"test "bounded" with fs {
        var i = 0
        while i < 129 { test.file(text.from_int(i),"") i = i + 1 }
    }"#,
    );
    assert_eq!(r["status"], "UNKNOWN", "{r}");
    assert_eq!(r["tests"][0]["failure"]["kind"], "resource_limit");
    assert_eq!(
        r["differential"]["reference"]["tests"][0]["failure"]["kind"],
        "resource_limit"
    );
}
