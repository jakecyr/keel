//! Public CLI contracts: no access to compiler internals and no shared build paths.
#[path = "../src/spawn.rs"]
mod spawn;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const CLI: &str = env!("CARGO_BIN_EXE_keel");

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        for _ in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "keel-e2e-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("cannot create test workspace: {e}"),
            }
        }
        panic!("cannot reserve test workspace")
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn write(&self, name: &str, source: &str) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, source).unwrap();
        path
    }
    fn example(&self, name: &str) -> PathBuf {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples")
            .join(name);
        let target = self.path(name);
        fs::copy(source, &target).unwrap();
        target
    }
    fn command(&self, executable: impl AsRef<Path>, args: &[&str]) -> Command {
        let mut command = Command::new(executable.as_ref());
        command.current_dir(&self.0).args(args);
        command
    }
    fn run(&self, args: &[&str]) -> Output {
        self.run_command(self.command(CLI, args))
    }
    fn run_command(&self, mut command: Command) -> Output {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let stdout = self.path(&format!("stdout-{id}"));
        let stderr = self.path(&format!("stderr-{id}"));
        command
            .stdin(Stdio::null())
            .stdout(fs::File::create(&stdout).unwrap())
            .stderr(fs::File::create(&stderr).unwrap());
        let mut child = ChildGuard::spawn(&mut command);
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "command exceeded 30 seconds: {command:?}"
            );
            thread::sleep(Duration::from_millis(5));
        };
        Output {
            status,
            stdout: fs::read(stdout).unwrap(),
            stderr: fs::read(stderr).unwrap(),
        }
    }
    fn json(&self, args: &[&str], success: bool) -> Value {
        let output = self.run(args);
        assert_eq!(
            output.status.success(),
            success,
            "{args:?}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stderr.is_empty(),
            "JSON diagnostics leaked to stderr: {output:?}"
        );
        serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|e| panic!("invalid JSON ({e}): {output:?}"))
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Child);
impl ChildGuard {
    fn spawn(command: &mut Command) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        Self(
            spawn::retry_executable_busy(
                || command.spawn(),
                std::time::Instant::now() + std::time::Duration::from_millis(250),
            )
            .unwrap(),
        )
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            // The isolated process group includes a CLI's compiler/test children.
            #[cfg(unix)]
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", self.0.id())])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn supplied_examples_build_and_execute_independent_native_artifacts() {
    let work = Workspace::new();
    for name in ["ownership", "web_server", "counterexample"] {
        work.example(&format!("{name}.keel"));
        let source = format!("{name}.keel");
        let binary = format!("artifacts/{name}");
        let emitted = format!("{name}.c");
        let built = work.json(
            &[
                "build", &source, "-o", &binary, "--emit-c", &emitted, "--json",
            ],
            true,
        );
        assert_eq!(built["status"], "BUILT");
        assert!(fs::metadata(work.path(&binary)).unwrap().len() > 0);
        assert!(
            fs::read_to_string(work.path(&emitted))
                .unwrap()
                .contains("int main(")
        );
    }
    // Source removal demonstrates that the native artifact has no runtime dependency on it.
    fs::remove_file(work.path("ownership.keel")).unwrap();
    let binary = work.path("artifacts/ownership");
    let output = work.run_command(work.command(&binary, &["--allow-stdout"]));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"hello!\n");
    let denied = work.run_command(work.command(&binary, &[]));
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty());
    let diagnostic: Value = serde_json::from_slice(&denied.stderr).unwrap();
    assert_eq!(diagnostic["kind"], "permission_denied_stdout");
    let output = work.run_command(work.command(work.path("artifacts/counterexample"), &[]));
    assert!(output.status.success());
}

#[test]
fn example_tests_are_repeatable_and_count_recorded_cases() {
    let work = Workspace::new();
    work.example("web_server.keel");
    let args = [
        "test",
        "web_server.keel",
        "--cases",
        "1000",
        "--seed",
        "42",
        "--json",
    ];
    let first = work.json(&args, true);
    let second = work.json(&args, true);
    assert_eq!(first, second);
    assert_eq!(first["status"], "TESTED");
    let cases: u64 = first["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["cases"].as_u64().unwrap())
        .sum();
    assert_eq!(cases, 2004);
    assert!(
        first["tests"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["status"] == "TESTED")
    );
}

#[test]
fn collections_project_builds_runs_and_checks_owned_collection_contracts() {
    let work = Workspace::new();
    work.example("collections.keel");
    let tested = work.json(
        &[
            "test",
            "collections.keel",
            "--cases",
            "1000",
            "--seed",
            "42",
            "--json",
        ],
        true,
    );
    assert_eq!(tested["status"], "TESTED");
    assert_eq!(tested["tests"].as_array().unwrap().len(), 4);
    work.json(
        &[
            "build",
            "collections.keel",
            "-o",
            "collection-app",
            "--json",
        ],
        true,
    );
    let output = work.run_command(work.command(work.path("collection-app"), &["--allow-stdout"]));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"4\n2\n1\n");
    for source in [
        "fn main() { var values = [1] list.push(edit values, list.len(values)) }",
        "fn main() { var values = [1] for value in values { list.push(edit values, value) } }",
        "fn identity(values: read List<Int>) -> List<Int> { return values }",
        "fn main() { let values = [1] let moved = take values assert list.len(values) == 1 }",
        "fn main() { match option.some(1) { Some(value) => { assert value == 1 } } }",
    ] {
        work.write("invalid.keel", source);
        let rejected = work.json(&["check", "invalid.keel", "--json"], false);
        assert_eq!(rejected["status"], "FAILED");
        assert!(rejected["diagnostics"].is_array(), "{rejected}");
    }
}

#[test]
fn diagnostics_are_source_linked_json_and_exit_nonzero() {
    let work = Workspace::new();
    work.write(
        "invalid.keel",
        "// Unicode 🌊\nfn answer() -> Int {\n return true\n}\n",
    );
    let output = work.run(&["check", "invalid.keel", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["status"], "FAILED");
    assert_eq!(result["diagnostics"][0]["kind"], "type_mismatch");
    assert_eq!(result["diagnostics"][0]["line"], 3);
    assert!(result["revision"].as_str().unwrap().starts_with('r'));
    let missing = work.run(&["check", "missing.keel", "--json"]);
    assert_eq!(missing.status.code(), Some(2));
    let value: Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(value["kind"], "tool_error");
}

#[test]
fn holes_block_reached_tests_and_release_builds_but_leave_other_tests_runnable() {
    let work = Workspace::new();
    work.example("holes.keel");
    let checked = work.json(&["check", "holes.keel", "--json"], false);
    assert_eq!(checked["status"], "INCOMPLETE");
    let tests = work.json(&["test", "holes.keel", "--json"], false);
    assert_eq!(tests["status"], "BLOCKED");
    assert_eq!(tests["tests"][0]["status"], "TESTED");
    assert_eq!(tests["tests"][1]["failure"]["kind"], "hole_reached");
    let selected = work.json(
        &["test", "holes.keel", "--filter", "unaffected", "--json"],
        true,
    );
    assert_eq!(selected["tests"].as_array().unwrap().len(), 1);
    let built = work.json(&["build", "holes.keel", "-o", "forbidden", "--json"], false);
    assert_eq!(built["status"], "FAILED");
    assert!(!work.path("forbidden").exists());
}

#[test]
fn shrink_and_explicit_replay_reproduce_the_same_assertion() {
    let work = Workspace::new();
    work.write(
        "property.keel",
        "property \"under ten\" (n in gen.int(min: 0, max: 1000)) { assert n < 10 }",
    );
    let result = work.json(
        &[
            "test",
            "property.keel",
            "--cases",
            "100",
            "--seed",
            "42",
            "--json",
        ],
        false,
    );
    let failure = &result["tests"][0]["failure"];
    assert_eq!(failure["kind"], "assertion_failure");
    assert_eq!(failure["value"], 10);
    assert_eq!(failure["shrunk"], true);
    assert_eq!(failure["replay"]["revision"], result["revision"]);
    let replay = work.json(
        &[
            "test",
            "property.keel",
            "--filter",
            "under ten",
            "--value",
            "10",
            "--json",
        ],
        false,
    );
    assert_eq!(replay["tests"][0]["cases"], 1);
    assert_eq!(replay["tests"][0]["failure"]["offset"], failure["offset"]);
    assert_eq!(replay["tests"][0]["failure"]["value"], failure["value"]);
    let pass = work.json(
        &[
            "test",
            "property.keel",
            "--filter",
            "under ten",
            "--value",
            "9",
            "--json",
        ],
        true,
    );
    assert_eq!(pass["tests"][0]["cases"], 1);
    let outside = work.json(
        &[
            "test",
            "property.keel",
            "--filter",
            "under ten",
            "--value",
            "-1",
            "--json",
        ],
        false,
    );
    assert_eq!(outside["kind"], "tool_error");
    let empty = work.json(
        &[
            "test",
            "property.keel",
            "--filter",
            "does not exist",
            "--json",
        ],
        false,
    );
    assert_eq!(empty["status"], "UNKNOWN");
    assert!(empty["tests"].as_array().unwrap().is_empty());
}

#[test]
fn worker_timeouts_and_empty_suites_are_unknown_instead_of_passed() {
    let work = Workspace::new();
    work.write(
        "loop.keel",
        "test \"loop\" { while true {} } test \"next\" { assert true }",
    );
    let started = Instant::now();
    let result = work.json(
        // This tests termination/continuation, not host startup performance.
        &["test", "loop.keel", "--timeout-ms", "500", "--json"],
        false,
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(result["status"], "UNKNOWN");
    assert_eq!(result["tests"][0]["failure"]["kind"], "execution_limit");
    assert_eq!(result["tests"][1]["status"], "TESTED");
    work.write("empty.keel", "fn main() {}");
    let empty = work.json(&["test", "empty.keel", "--json"], false);
    assert_eq!(empty["status"], "UNKNOWN");
    for args in [
        ["--cases", "0"],
        ["--cases", "1000001"],
        ["--timeout-ms", "0"],
        ["--timeout-ms", "60001"],
    ] {
        let invalid = work.json(&["test", "empty.keel", args[0], args[1], "--json"], false);
        assert_eq!(invalid["kind"], "tool_error");
    }
}

#[test]
fn agent_inspect_edit_test_review_roundtrip_preserves_approved_source() {
    let work = Workspace::new();
    let original = "// Approved contract and test must survive.\npub fn answer() -> Int ensures result == 42 { return 0 }\nfn main() {}\ntest \"approved answer\" { assert answer() == 42 }\n";
    work.write("app.keel", original);
    work.write("baseline.keel", original);
    let inspected = work.json(
        &["inspect", "app.keel", "--symbol", "answer", "--json"],
        true,
    );
    assert_eq!(inspected["functions"][0]["target"], "fn:answer");
    assert_eq!(inspected["functions"][0]["contracts"]["ensures"], 1);
    let request = json!({"base_revision":inspected["revision"],"target":"fn:answer","operation":"replace_body","source":"{ return 42 }","run":"affected_checks_and_tests"});
    work.write("edit.json", &request.to_string());
    let edited = work.json(
        &["edit", "app.keel", "--request", "edit.json", "--json"],
        true,
    );
    assert_eq!(edited["status"], "APPLIED");
    assert_eq!(edited["evidence"]["status"], "TESTED");
    assert_eq!(
        fs::read_to_string(work.path("app.keel")).unwrap(),
        original.replace("{ return 0 }", "{ return 42 }")
    );
    assert_ne!(edited["revision"], inspected["revision"]);
    let tested = work.json(&["test", "app.keel", "--json"], true);
    assert_eq!(tested["revision"], edited["revision"]);
    let review = work.json(
        &["review", "app.keel", "--against", "baseline.keel", "--json"],
        true,
    );
    assert_eq!(review["changes"].as_array().unwrap().len(), 1);
    assert_eq!(review["changes"][0]["body_changed"], true);
    assert_eq!(review["changes"][0]["interface_or_contract_changed"], false);
    let stale = work.json(
        &["edit", "app.keel", "--request", "edit.json", "--json"],
        false,
    );
    assert!(
        stale["message"]
            .as_str()
            .unwrap()
            .contains("stale_revision")
    );
    assert_eq!(
        fs::read_to_string(work.path("app.keel")).unwrap(),
        original.replace("{ return 0 }", "{ return 42 }")
    );
}

#[test]
fn invalid_failed_blocked_timed_out_and_escaping_edits_roll_back_atomically() {
    let work = Workspace::new();
    let original = "pub fn answer() -> Int ensures result == 42 { return 42 }\ntest \"approved\" { assert answer() == 42 }\n";
    work.write("app.keel", original);
    let revision = work.json(&["inspect", "app.keel", "--json"], true)["revision"].clone();
    for body in [
        "{ return true }",
        "{ return 0 }",
        "{ return hole(\"unfinished\") }",
        "{ while true {} return 42 }",
        "{ return 42 } test \"bypass\" { assert true }",
        "{ return 42 } // swallow remaining source",
    ] {
        work.write("edit.json", &json!({"base_revision":revision,"target":"fn:answer","operation":"replace_body","source":body,"run":"affected_checks_and_tests"}).to_string());
        let result = work.json(
            &[
                "edit",
                "app.keel",
                "--request",
                "edit.json",
                "--timeout-ms",
                "40",
                "--filter",
                "nothing",
                "--value",
                "42",
                "--json",
            ],
            false,
        );
        assert_eq!(result["status"], "FAILED", "{body}: {result}");
        assert_eq!(
            fs::read_to_string(work.path("app.keel")).unwrap(),
            original,
            "{body}"
        );
        assert!(fs::read_dir(&work.0).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("keel-tmp")
        }));
    }
    work.write("edit.json", &json!({"base_revision":revision,"target":"fn:answer","operation":"replace_test","source":"{ assert true }"}).to_string());
    work.json(
        &["edit", "app.keel", "--request", "edit.json", "--json"],
        false,
    );
    assert_eq!(fs::read_to_string(work.path("app.keel")).unwrap(), original);
}

#[test]
fn inspect_reports_truncation_and_explain_validates_utf8_boundaries() {
    let work = Workspace::new();
    let source = "// 🌊\npub fn answer() -> Int { return 42 }\n";
    work.write("app.keel", source);
    let full = work.json(
        &["inspect", "app.keel", "--symbol", "answer", "--json"],
        true,
    );
    assert_eq!(full["incomplete"], false);
    let small = work.json(
        &[
            "inspect",
            "app.keel",
            "--symbol",
            "answer",
            "--max-chars",
            "9",
            "--json",
        ],
        true,
    );
    assert_eq!(small["incomplete"], true);
    assert_eq!(
        small["functions"][0]["source"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        9
    );
    let explained = work.json(&["explain", "app.keel", "--offset", "3", "--json"], true);
    assert_eq!(explained["line"], 1);
    work.json(&["explain", "app.keel", "--offset", "4", "--json"], false);
    work.json(
        &["explain", "app.keel", "--offset", "99999", "--json"],
        false,
    );
}

#[test]
fn build_outputs_cannot_alias_source_or_each_other() {
    let work = Workspace::new();
    let source = "fn main() {}\n";
    work.write("app.keel", source);
    for args in [
        vec!["build", "app.keel", "-o", "app.keel", "--json"],
        vec!["build", "app.keel", "-o", "./app.keel", "--json"],
        vec![
            "build", "app.keel", "-o", "binary", "--emit-c", "app.keel", "--json",
        ],
        vec![
            "build", "app.keel", "-o", "binary", "--emit-c", "./binary", "--json",
        ],
    ] {
        work.json(&args, false);
        assert_eq!(fs::read_to_string(work.path("app.keel")).unwrap(), source);
    }
    fs::hard_link(work.path("app.keel"), work.path("hardlink")).unwrap();
    work.json(&["build", "app.keel", "-o", "hardlink", "--json"], false);
    assert_eq!(fs::read_to_string(work.path("app.keel")).unwrap(), source);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(work.path("app.keel"), work.path("symlink")).unwrap();
        work.json(&["build", "app.keel", "-o", "symlink", "--json"], false);
        work.json(
            &[
                "build", "app.keel", "-o", "binary", "--emit-c", "symlink", "--json",
            ],
            false,
        );
        assert_eq!(fs::read_to_string(work.path("app.keel")).unwrap(), source);
    }
}

#[test]
fn unknown_duplicate_and_missing_cli_options_are_errors() {
    let work = Workspace::new();
    work.write("app.keel", "fn main() {}\n");
    for args in [
        vec!["check", "app.keel", "--typo", "--json"],
        vec!["test", "app.keel", "--cases", "1", "--cases", "2", "--json"],
        vec!["test", "app.keel", "--cases", "--json"],
        vec!["test", "app.keel", "--filter", "--json"],
        vec!["build", "app.keel", "-o", "--json"],
    ] {
        let result = work.json(&args, false);
        assert_eq!(result["kind"], "tool_error");
    }
}

#[test]
fn replay_requires_one_property_and_exact_filter_precedes_substring_matching() {
    let work = Workspace::new();
    work.write("app.keel", "test \"ordinary\" { assert true }\nproperty \"range\" (n in gen.int(min: 0, max: 10)) { assert n >= 0 }\nproperty \"range extended\" (n in gen.int(min: 0, max: 10)) { assert n >= 0 }\n");
    for args in [
        vec!["test", "app.keel", "--value", "1", "--json"],
        vec![
            "test", "app.keel", "--value", "1", "--filter", "ordinary", "--json",
        ],
    ] {
        let result = work.json(&args, false);
        assert_eq!(result["kind"], "tool_error");
    }
    let exact = work.json(
        &[
            "test", "app.keel", "--value", "1", "--filter", "range", "--json",
        ],
        true,
    );
    assert_eq!(exact["tests"].as_array().unwrap().len(), 1);
    assert_eq!(exact["tests"][0]["name"], "range");
}

#[cfg(unix)]
#[test]
fn native_compiler_hangs_are_bounded_and_do_not_publish_artifacts() {
    use std::os::unix::fs::PermissionsExt;
    let work = Workspace::new();
    work.write("app.keel", "fn main() {}\n");
    let fake_cc = work.write("fake-cc", "#!/bin/sh\nwhile :; do :; done\n");
    fs::set_permissions(&fake_cc, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = work.command(CLI, &["build", "app.keel", "-o", "binary", "--json"]);
    command
        .env("CC", &fake_cc)
        .env("KEEL_BUILD_TIMEOUT_MS", "100");
    let start = Instant::now();
    let output = work.run_command(command);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(output.status.code(), Some(2));
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["kind"], "tool_error");
    assert!(
        error["message"].as_str().unwrap().contains("limit"),
        "{error}"
    );
    assert!(!work.path("binary").exists());
    assert_eq!(
        fs::read_to_string(work.path("app.keel")).unwrap(),
        "fn main() {}\n"
    );
}

#[test]
fn suite_budget_caps_combined_work_and_tests_cannot_request_external_effects() {
    let work = Workspace::new();
    work.write("budget.keel", "test \"first\" { while true {} }\ntest \"second\" { while true {} }\ntest \"last\" { assert true }\n");
    let started = Instant::now();
    let limited = work.json(
        &[
            "test",
            "budget.keel",
            "--timeout-ms",
            "1000",
            "--budget-ms",
            "1",
            "--json",
        ],
        false,
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(limited["status"], "UNKNOWN");
    assert_eq!(limited["limits"]["suite_ms"], 1);
    assert_eq!(limited["tests"][2]["status"], "UNKNOWN");
    assert_eq!(
        limited["tests"][2]["failure"]["kind"],
        "suite_execution_limit"
    );
    assert_eq!(limited["tests"][2]["cases"], 0);
    work.write("permission.keel", "fn write() effects { io.stdout } { io.println(\"secret\") }\ntest \"permission\" { write() }\n");
    let permission = work.json(&["test", "permission.keel", "--json"], false);
    assert_eq!(permission["status"], "FAILED");
    assert_eq!(permission["diagnostics"][0]["kind"], "effect_not_allowed");
    assert_eq!(
        limited["limits"]["memory_enforced"],
        cfg!(target_os = "linux")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_memory_limit_is_unknown_and_does_not_skip_following_tests() {
    let work = Workspace::new();
    work.write("allocation.keel", "test \"allocation\" { var data = text.clone(\"a\") while true { data = text.concat(data, data) } }\ntest \"after\" { assert true }\n");
    let limited = work.json(
        &[
            "test",
            "allocation.keel",
            "--memory-mib",
            "32",
            "--timeout-ms",
            "2000",
            "--json",
        ],
        false,
    );
    assert_eq!(limited["status"], "UNKNOWN");
    assert_eq!(limited["tests"][0]["failure"]["kind"], "allocation_failed");
    assert_eq!(limited["tests"][1]["status"], "TESTED");
    assert_eq!(limited["limits"]["memory_enforced"], true);
}

#[cfg(unix)]
#[test]
fn excessive_backend_diagnostics_are_drained_and_bounded() {
    use std::os::unix::fs::PermissionsExt;
    let work = Workspace::new();
    work.write("app.keel", "fn main() {}\n");
    let fake_cc = work.write("fake-cc", "#!/bin/sh\ni=0\nwhile [ \"$i\" -lt 10000 ]; do\n  printf 'compiler error compiler error compiler error compiler error compiler error compiler error\\n' >&2\n  i=$((i + 1))\ndone\nexit 1\n");
    fs::set_permissions(&fake_cc, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = work.command(CLI, &["build", "app.keel", "-o", "binary", "--json"]);
    command.env("CC", fake_cc);
    let output = work.run_command(command);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        output.stdout.len() < 100_000,
        "backend diagnostics escaped capture limit"
    );
    let failure: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(failure["kind"], "tool_error");
    assert!(!work.path("binary").exists());
}

#[test]
fn input_size_and_recursive_syntax_have_structured_resource_limits() {
    let work = Workspace::new();
    work.write(
        "large.keel",
        &format!("//{}\nfn main() {{}}", "x".repeat(4 * 1024 * 1024)),
    );
    let large = work.json(&["check", "large.keel", "--json"], false);
    assert_eq!(large["kind"], "tool_error");
    assert!(large["message"].as_str().unwrap().contains("input_limit"));
    let samples = [
        format!(
            "fn main() {{ let n = {}1{} }}",
            "(".repeat(1000),
            ")".repeat(1000)
        ),
        format!(
            "fn main() {{ {}assert true {} }}",
            "if true { ".repeat(1000),
            "}".repeat(1000)
        ),
        format!("fn main() {{ let n = {}1 }}", "1 + ".repeat(1000)),
        format!("fn main() {{ let n = {}true }}", "!".repeat(1000)),
    ];
    for source in samples {
        work.write("deep.keel", &source);
        let limited = work.json(&["check", "deep.keel", "--json"], false);
        assert_eq!(
            limited["diagnostics"][0]["kind"], "resource_limit",
            "{limited}"
        );
    }
    fs::write(work.path("invalid-utf8.keel"), [0xff, 0xfe]).unwrap();
    let invalid = work.json(&["check", "invalid-utf8.keel", "--json"], false);
    assert_eq!(invalid["kind"], "tool_error");
}

#[test]
fn malformed_source_corpus_never_panics_or_emits_unstructured_diagnostics() {
    let work = Workspace::new();
    let source = "// Unicode 🌊\npub fn answer(value: Int) -> Int ensures result >= 0 { if value < 0 { return -value } return value }\ntest \"answer\" { assert answer(2) == 2 }\n";
    // Token and delimiter deletions at UTF-8 boundaries exercise both lexer and parser.
    let boundaries: Vec<_> = source.char_indices().map(|(at, _)| at).collect();
    for index in (0..boundaries.len()).step_by(5) {
        let start = boundaries[index];
        let end = boundaries.get(index + 3).copied().unwrap_or(source.len());
        let mutated = format!("{}{}", &source[..start], &source[end..]);
        work.write("mutated.keel", &mutated);
        let output = work.run(&["check", "mutated.keel", "--json"]);
        assert!(
            matches!(output.status.code(), Some(0..=2)),
            "compiler crashed: {output:?}"
        );
        assert!(output.stderr.is_empty(), "{output:?}");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(result["status"].is_string(), "{result}");
    }
}

fn response(port: u16, fragments: &[&[u8]]) -> String {
    let mut stream =
        TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    for fragment in fragments {
        stream.write_all(fragment).unwrap();
        if fragments.len() > 1 {
            thread::sleep(Duration::from_millis(5));
        }
    }
    // A bounded server may already have closed after rejecting an oversized
    // request. Still read and validate its full response below.
    if let Err(error) = stream.shutdown(Shutdown::Write) {
        assert_eq!(error.kind(), std::io::ErrorKind::NotConnected);
    }
    let mut result = Vec::new();
    match stream.read_to_end(&mut result) {
        Ok(_) => (),
        // Closing a bounded request with unread excess bytes may reset TCP after the response.
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset && !result.is_empty() => (),
        Err(e) => panic!("reading HTTP response: {e}"),
    }
    String::from_utf8(result).unwrap()
}

#[test]
fn native_web_project_handles_fragmentation_invalid_requests_and_permissions() {
    let work = Workspace::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let source = include_str!("../examples/web_server.keel")
        .replace("http.serve(8080,", &format!("http.serve({port},"));
    work.write("web.keel", &source);
    work.json(&["build", "web.keel", "-o", "server", "--json"], true);
    let binary = work.path("server");
    for args in [
        vec![],
        vec!["--allow-net=0.0.0.0:8080"],
        vec!["--allow-stdout"],
    ] {
        let denied = work.run_command(work.command(&binary, &args));
        assert!(!denied.status.success());
        let error: Value = serde_json::from_slice(&denied.stderr).unwrap();
        assert_eq!(error["kind"], "permission_denied_net");
    }
    drop(listener);
    let mut command = work.command(&binary, &[&format!("--allow-net=127.0.0.1:{port}")]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut server = ChildGuard::spawn(&mut command);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            server.0.try_wait().unwrap().is_none(),
            "server exited before readiness"
        );
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "server never listened");
        thread::sleep(Duration::from_millis(10));
    }
    for (path, status, body) in [
        ("/", 200, "Hello from Keel!\n"),
        ("/health?ready=1", 200, "ok\n"),
        ("/square", 200, "144\n"),
        ("/missing", 404, "not found\n"),
    ] {
        let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let actual = response(
            port,
            &[
                &request.as_bytes()[..2],
                &request.as_bytes()[2..request.len() - 2],
                b"\r\n",
            ],
        );
        assert!(
            actual.starts_with(&format!("HTTP/1.1 {status} ")),
            "{actual}"
        );
        assert_eq!(actual.split_once("\r\n\r\n").unwrap().1, body);
        assert!(actual.contains(&format!("Content-Length: {}\r\n", body.len())));
    }
    let oversized = format!("GET / HTTP/1.1\r\nX-Large: {}", "a".repeat(17000));
    for (request, status) in [
        (b"nonsense\r\n\r\n".as_slice(), 400),
        (b"GET / HTTP/2.0\r\n\r\n", 400),
        (b"GET / HTTP/1.1\r\n", 400),
        (b"GET /\0 HTTP/1.1\r\n\r\n", 400),
        (b"POST / HTTP/1.1\r\n\r\n", 405),
        (oversized.as_bytes(), 400),
    ] {
        let actual = response(port, &[request]);
        assert!(
            actual.starts_with(&format!("HTTP/1.1 {status} ")),
            "{actual}"
        );
        assert!(server.0.try_wait().unwrap().is_none());
    }
    let final_response = response(port, &[b"GET /health HTTP/1.0\r\n\r\n"]);
    assert!(final_response.ends_with("ok\n"));
}

#[test]
fn all_application_examples_check_test_both_engines_and_build_offline() {
    let work = Workspace::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    // Intentionally failing teaching fixtures are covered separately with their
    // required FAILED/BLOCKED outcomes. No live API calls or game workers launch here.
    let projects = [
        ("ownership.keel", true),
        ("collections.keel", true),
        ("web_server.keel", true),
        ("stdlib.keel", true),
        ("web", true),
        ("http_app", true),
        ("catalog_api", true),
        ("gradebook", true),
        ("inventory", true),
        ("jev", true),
        ("evolving_arena", true),
        ("jev_pong", true),
        ("evolving_arena/worker-blue.json", true),
        ("evolving_arena/worker-red.json", true),
        ("jev_pong/left-worker.json", false),
        ("jev_pong/right-worker.json", false),
    ];
    for (index, (project, has_tests)) in projects.iter().enumerate() {
        let path = root.join(project);
        let path = path.to_str().unwrap();
        let formatted = work.json(&["fmt", path, "--check", "--json"], true);
        assert_eq!(formatted["status"], "FORMATTED", "{project}: {formatted}");
        let linted = work.json(&["lint", path, "--deny-warnings", "--json"], true);
        assert_eq!(linted["status"], "LINTED", "{project}: {linted}");
        let checked = work.json(&["check", path, "--json"], true);
        assert_eq!(checked["status"], "CHECKED", "{project}: {checked}");
        // Some worker manifests deliberately contain no tests; build them, but
        // do not turn empty-suite UNKNOWN into successful testing evidence.
        if *has_tests {
            let tested = work.json(
                &["test", path, "--engine", "both", "--cases", "30", "--json"],
                true,
            );
            assert_eq!(tested["status"], "TESTED", "{project}: {tested}");
        }
        let output = work.path(&format!("example-{index}"));
        work.json(
            &["build", path, "-o", output.to_str().unwrap(), "--json"],
            true,
        );
    }
    for name in [
        "http.serve_api",
        "http.path",
        "http.query",
        "http.header",
        "json.set",
        "json.array_len",
    ] {
        let api = work.json(&["api", name, "--json"], true);
        assert_eq!(api["name"], name);
    }
}

#[test]
fn affected_tests_follow_contracts_recursion_and_workers_in_both_engines() {
    let work = Workspace::new();
    let source = r#"
        fn permitted(n: Int) -> Bool { return n >= 0 }
        fn step(n: Int) -> Int requires permitted(n) {
            if n == 0 { return 0 }
            return bounce(n - 1) + 1
        }
        fn bounce(n: Int) -> Int { return step(n) }
        fn unused() -> Int { return hole("later") }
        test "unrelated" { assert false }
        test "map" { assert parallel.map([0, 1], bounce) == [0, 1] }
        property "test:direct" (n in gen.int(min: 0, max: 3)) { assert step(n) == n }
    "#;
    work.write("app.keel", source);
    let info = work.json(
        &[
            "agent",
            "context",
            "app.keel",
            "--symbol",
            "permitted",
            "--json",
        ],
        true,
    );
    assert_eq!(
        info["context"]["affected_tests"],
        json!(["map", "test:direct"])
    );
    let result = work.json(
        &[
            "test",
            "app.keel",
            "--affected-by",
            "permitted",
            "--engine",
            "both",
            "--json",
        ],
        true,
    );
    assert_eq!(result["selection"]["selected"], 2);
    assert_eq!(result["selection"]["omitted"], 1);
    assert_eq!(result["holes"][0]["id"], "later");
    assert_eq!(result["revision"], info["context"]["revision"]);
    assert_eq!(result["differential"]["status"], "TESTED");
    assert_eq!(result["tests"][0]["name"], "map");
    assert_eq!(result["tests"][1]["name"], "test:direct");
    let empty = work.json(
        &[
            "test",
            "app.keel",
            "--affected-by",
            "unused",
            "--engine",
            "both",
            "--json",
        ],
        false,
    );
    assert_eq!(empty["status"], "UNKNOWN");
    assert_eq!(empty["differential"]["status"], "UNKNOWN");
    assert_eq!(empty["selection"]["selected"], 0);
    let full = work.json(&["test", "app.keel", "--engine", "both", "--json"], false);
    assert_eq!(full["status"], "FAILED");
    assert_eq!(full["tests"][0]["name"], "unrelated");
    for args in [
        vec!["--affected-by", "missing"],
        vec!["--affected-by", "step", "--filter", "map"],
        vec!["--since", "app.keel", "--affected-by", "step"],
    ] {
        let mut flags = vec!["test", "app.keel", "--json"];
        flags.extend(args);
        assert_eq!(work.json(&flags, false)["kind"], "tool_error");
    }
    work.write("bad.keel", &format!("{source} fn broken() {{ assert 0 }}"));
    assert_eq!(
        work.json(
            &["test", "bad.keel", "--affected-by", "step", "--json"],
            false
        )["diagnostics"][0]["kind"],
        "type_mismatch"
    );
}

#[test]
fn since_compares_checked_projects_including_changed_and_removed_tests() {
    let work = Workspace::new();
    for dir in ["before", "now"] {
        work.json(&["init", dir, "--json"], true);
        work.write(
            &format!("{dir}/src/main.keel"),
            "fn leaf() -> Int { return 1 } fn call() -> Int { return leaf() }",
        );
    }
    let suite = r#"test "stable" { assert true }
        test "indirect" { assert call() == 1 }
        property "bounds" (n in gen.int(min: 0, max: 1)) { assert n >= 0 }
        test "deleted" { assert true }"#;
    work.write("before/tests/acceptance.keel", suite);
    work.write(
        "now/src/main.keel",
        "fn leaf() -> Int ensures result == 2 { return 2 } fn call() -> Int { return leaf() }",
    );
    work.write(
        "now/tests/acceptance.keel",
        &suite
            .replace("deleted", "added")
            .replace("max: 1", "max: 2"),
    );
    let report = work.json(
        &[
            "test", "now", "--since", "before", "--engine", "both", "--json",
        ],
        false,
    );
    assert_eq!(report["status"], "FAILED");
    assert_eq!(report["selection"]["total"], 4);
    assert_eq!(report["selection"]["selected"], 3);
    assert_eq!(report["selection"]["changed_functions"], json!(["leaf"]));
    assert_eq!(
        report["selection"]["changed_tests"],
        json!(["bounds", "added"])
    );
    assert_eq!(report["selection"]["removed_tests"], json!(["deleted"]));
    assert_eq!(report["selection"]["test_declarations_changed"], true);
    assert_eq!(report["tests"][0]["name"], "indirect");
    assert_eq!(report["tests"][0]["failure"]["line"], 2);
    assert_eq!(report["differential"]["mismatches"], json!([]));
    let same = work.json(&["test", "now", "--since", "now", "--json"], false);
    assert_eq!(same["status"], "UNKNOWN");
    assert_eq!(same["selection"]["omitted"], 4);
    work.write("bad.keel", "fn broken() { assert 0 }");
    assert_eq!(
        work.json(&["test", "now", "--since", "bad.keel", "--json"], false)["kind"],
        "tool_error"
    );
}

fn cached(work: &Workspace, args: &[&str], success: bool) -> Value {
    let mut command = work.command(CLI, args);
    command
        .env("KEEL_CACHE_DIR", work.path("cache"))
        .arg("--json");
    let result = work.run_command(command);
    assert_eq!(
        result.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn object_reuse_keeps_shared_permissions_and_invalidates_the_changed_body() {
    let w = Workspace::new();
    let source = r#"
fn get()->Int {return 1}
fn show() effects {io.stdout}{io.println(text.from_int(get()))}
fn main() effects {io.stdout} {show()}
"#;
    let build = [
        "build",
        "a.keel",
        "--incremental",
        "-o",
        "app",
        "--emit-c",
        "app.c",
    ];
    w.write("a.keel", source);
    let first = cached(&w, &build, true);
    assert_eq!(first["build"]["compiled_objects"], 4);
    assert_eq!(cached(&w, &build, true)["build"]["reused_objects"], 4);
    assert!(
        !w.run_command(w.command(w.path("app"), &[]))
            .status
            .success()
    );
    w.write("a.keel", &source.replace("return 1", "return 2"));
    let changed = cached(&w, &build, true);
    assert_eq!(changed["build"]["compiled_objects"], 1);
    assert_eq!(changed["build"]["reused_objects"], 3);
    assert_eq!(
        w.run_command(w.command(w.path("app"), &["--allow-stdout"]))
            .stdout,
        b"2\n"
    );
    let object = fs::read_dir(w.path("cache/v1"))
        .unwrap()
        .flatten()
        .find(|f| f.file_name().to_string_lossy().starts_with("object-"))
        .unwrap();
    // Corrupt all entries (including any old variant). No stale object is linked.
    assert!(object.path().is_file());
    for f in fs::read_dir(w.path("cache/v1")).unwrap().flatten() {
        fs::write(f.path(), "corrupt").unwrap();
    }
    assert_eq!(cached(&w, &build, true)["build"]["compiled_objects"], 4);
}

#[test]
fn cached_passes_follow_transitive_calls_contracts_fixtures_and_budgets() {
    let w = Workspace::new();
    let source = r#"
fn leaf() -> Int {return 3}
fn wrapped() -> Int ensures result==leaf() {return 3}
test "contract" {assert wrapped()==3}
test "clock" with clock(3) {assert clock.millis()==3}
"#;
    w.write("a.keel", source);
    let args = [
        "test",
        "a.keel",
        "--reuse-tests",
        "--engine",
        "both",
        "--incremental",
    ];
    assert_eq!(cached(&w, &args, true)["cache"]["stored"], 2);
    let hit = cached(&w, &args, true);
    assert_eq!(hit["cache"]["reused"], 2);
    assert_eq!(hit["cache"]["executed"], 0);
    assert_eq!(hit["differential"]["reference"]["tests"][0]["cached"], true);
    assert!(hit["build"].is_null());
    for extra in [
        ["--seed", "19"],
        ["--cases", "10"],
        ["--timeout-ms", "1550"],
        ["--budget-ms", "20000"],
        ["--memory-mib", "512"],
    ] {
        let mut modified = args.to_vec();
        modified.extend(extra);
        assert_eq!(cached(&w, &modified, true)["cache"]["reused"], 0);
    }
    w.write("a.keel", &source.replacen("return 3", "return 4", 1));
    for _ in 0..2 {
        let r = cached(&w, &args, false);
        assert_eq!(r["cache"]["reused"], 1);
        assert_eq!(r["tests"][0]["failure"]["kind"], "postcondition_failure");
        assert_eq!(r["tests"][1]["cached"], true);
    }
    w.write("a.keel", &source.replace("clock(3)", "clock(9)"));
    let r = cached(&w, &args, false);
    assert_eq!(r["tests"][1]["failure"]["comparison"]["actual"], 9);
    assert_eq!(r["tests"][0]["cached"], true);
    w.write("a.keel", source);
    assert!(w.json(&["test", "a.keel", "--json"], true)["cache"].is_null());
    for f in fs::read_dir(w.path("cache/v1")).unwrap().flatten() {
        if f.file_name().to_string_lossy().starts_with("pass-") {
            fs::write(f.path(), "corrupt").unwrap();
        }
    }
    assert_eq!(cached(&w, &args, true)["cache"]["reused"], 0);
    let reference = ["test", "a.keel", "--reuse-tests", "--engine", "reference"];
    assert_eq!(cached(&w, &reference, true)["cache"]["reused"], 0);
    assert_eq!(cached(&w, &reference, true)["cache"]["reused"], 2);
    let none = cached(
        &w,
        &["test", "a.keel", "--reuse-tests", "--filter", "absent"],
        false,
    );
    assert_eq!(none["status"], "UNKNOWN");
}

#[test]
fn cached_structured_cases_have_shared_inputs_and_reachability() {
    let w = Workspace::new();
    for file in ["offline.keel", "model.keel", "data.keel"] {
        w.example(file);
        let args = [
            "test",
            file,
            "--engine",
            "both",
            "--incremental",
            "--reuse-tests",
        ];
        let run = cached(&w, &args, true);
        assert_eq!(run["differential"]["status"], "TESTED");
        let rebased = cached(&w, &args, true);
        assert_eq!(
            rebased["cache"]["reused"],
            run["tests"].as_array().unwrap().len()
        );
    }
}

#[test]
fn profile_counts_instrumented_calls_without_changing_results() {
    let w = Workspace::new();
    w.example("scans.keel");
    let report = cached(
        &w,
        &[
            "test",
            "scans.keel",
            "--engine",
            "both",
            "--profile",
            "--reuse-tests",
            "--cases",
            "32",
        ],
        true,
    );
    assert!(report["cache"].is_null());
    assert_eq!(report["reference_profile"]["cases"], 33);
    assert_eq!(report["reference_profile"]["calls"]["matches"], 32);
    assert!(report["timing_us"]["total"].is_number());
    let after = cached(
        &w,
        &[
            "build",
            "scans.keel",
            "--incremental",
            "--profile",
            "-o",
            "profiled",
        ],
        true,
    );
    assert!(after["timing_us"]["command"].is_number());
    let result = w.run_command(w.command(w.path("profiled"), &[]));
    assert!(result.status.success());
    assert!(result.stdout.is_empty());
    let profile = serde_json::from_slice::<Value>(&result.stderr).unwrap();
    assert_eq!(profile["profile"]["calls"]["matches"], 1);
    assert_eq!(profile["profile"]["calls"]["main"], 1);
    assert!(profile["profile"]["allocation_requests"].as_u64().unwrap() > 0);
    assert!(profile["profile"]["requested_bytes"].as_u64().unwrap() >= 40);
}

#[test]
fn locked_packages_are_local_namespaced_and_transitively_checked() {
    let w = Workspace::new();
    fs::create_dir(w.path("vendor")).unwrap();
    let manifest = include_str!("../examples/packages/keel.json");
    let library = include_str!("../examples/packages/vendor/scores.keel");
    let app = include_str!("../examples/packages/main.keel");
    w.write("keel.json", manifest);
    w.write("main.keel", app);
    w.write("vendor/scores.keel", library);
    let no_lock = w.json(&["test", ".", "--json"], false);
    assert!(
        no_lock["message"]
            .as_str()
            .unwrap()
            .contains("package_lock_mismatch")
    );
    let locked = w.json(&["lock", "--json"], true);
    assert_eq!(locked["status"], "LOCKED");
    assert_eq!(
        fs::read_to_string(w.path("keel.lock")).unwrap(),
        include_str!("../examples/packages/keel.lock")
    );
    let args = [
        "test",
        ".",
        "--engine",
        "both",
        "--affected-by",
        "scores.floor",
        "--json",
    ];
    let good = w.json(&args, true);
    assert_eq!(good["selection"]["selected"], 1);
    assert_eq!(good["differential"]["status"], "TESTED");
    let inspect = w.json(
        &["inspect", ".", "--symbol", "scores.clamp", "--json"],
        true,
    );
    assert_eq!(
        inspect["functions"][0]["dependencies"][0]["name"],
        "scores.floor"
    );
    let request = json!({"target":"fn:scores.clamp","operation":"replace_body","source":"{return 1}","base_revision":good["revision"]});
    w.write("request.json", &request.to_string());
    let protected = w.json(&["edit", ".", "--request", "request.json", "--json"], false);
    assert!(
        protected.to_string().contains("package_protected"),
        "{protected}"
    );
    w.write(
        "vendor/scores.keel",
        &library.replace("return 100", "return 101"),
    );
    w.json(&["check", "--json"], false);
    w.json(&["lock", "--json"], true);
    let fail = w.json(&args, false);
    assert_eq!(fail["tests"][0]["failure"]["kind"], "assertion_failure");
    assert_eq!(fail["differential"]["status"], "TESTED");
    w.write("main.keel", "fn main(){scores.floor(12)}");
    let private = w.json(&["check", "--json"], false);
    assert_eq!(private["diagnostics"][0]["kind"], "private_function");
    w.write("main.keel", "fn main(){parallel.map([],scores.floor)}");
    let private = w.json(&["check", "--json"], false);
    assert_eq!(private["diagnostics"][0]["kind"], "private_function");
    w.write(
        "keel.json",
        &manifest.replace("vendor/scores.keel", "../scores.keel"),
    );
    w.json(&["lock", "--json"], false);
    w.write("keel.json", &manifest.replace("\"scores\"", "\"other\""));
    w.json(&["lock", "--json"], false);
}

#[test]
fn inline_packages_reject_invalid_or_duplicate_namespaces() {
    let w = Workspace::new();
    let code = "package math { fn private(x:Int)->Int{return x} pub fn twice(x:Int)->Int{return private(x)*2} } test \"case\" { assert math.twice(2)==4 }";
    w.write("math.keel", code);
    assert_eq!(
        w.json(&["test", "math.keel", "--engine", "both", "--json"], true)["status"],
        "TESTED"
    );
    for source in [
        "package list {pub fn get()->Int{return 0}}",
        "package a {test \"bad\"{}}",
        "package a {} package a {}",
        "package a {pub fn missing(){}",
    ] {
        w.write("math.keel", source);
        w.json(&["check", "math.keel", "--json"], false);
    }
}

#[test]
fn wasm_exports_preserve_checked_arithmetic_loops_short_circuit_and_contracts() {
    let w = Workspace::new();
    let src = format!(
        "{}\n{}",
        include_str!("../examples/kernels.keel"),
        r#"
    pub fn add(a:Int,b:Int)->Int{return a+b}
    pub fn sub(a:Int,b:Int)->Int{return a-b}
    pub fn mul(a:Int,b:Int)->Int{return a*b}
    pub fn div(a:Int,b:Int)->Int{return a/b}
    pub fn rem(a:Int,b:Int)->Int{return a%b}
    pub fn sign(a:Int)->Int{if a<0{return -a} return a}
    pub fn branch(skip:Bool,n:Int)->Bool{return skip || (4/n == 1)}
    pub fn bad_post(n:Int)->Int ensures result!=n {return n}
    pub fn check(n:Int){assert n>0}
    fn private_helper() effects{io.stdout}{io.println("unreachable")}
    "#
    );
    w.write("app.keel", &src);
    let build = [
        "build",
        "app.keel",
        "--target",
        "wasm",
        "-o",
        "kernel.wasm",
        "--json",
    ];
    let report = w.json(&build, true);
    assert_eq!(report["backend"], "WebAssembly");
    let node = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wasm.cjs");
    let result = w.run_command(w.command("node", &[node.to_str().unwrap(), "kernel.wasm"]));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = fs::read(w.path("kernel.wasm")).unwrap();
    w.json(&build, true);
    assert_eq!(bytes, fs::read(w.path("kernel.wasm")).unwrap());
    for invalid in [
        "pub fn get()->Text{return \"a\"}",
        "pub fn external() effects {io.stdout}{io.println(\"x\")}",
        "pub fn unsupported()->Int{return list.len([1])}",
        "pub fn empty()->Int{return hole(\"value\")}",
        "fn private(){}",
    ] {
        w.write("app.keel", invalid);
        w.json(&build, false);
        assert_eq!(bytes, fs::read(w.path("kernel.wasm")).unwrap());
    }
}

#[test]
fn incremental_workers_reexecute_cases_and_reject_damaged_or_changed_binaries() {
    let w = Workspace::new();
    let source = r#"fn val() -> Int { return 3 }
property "fresh" (x in gen.int(min: 0, max: 10)) { assert val() + x == 3 + x }"#;
    w.write("worker.keel", source);
    let args = ["test", "worker.keel", "--incremental", "--engine", "both"];
    let cold = cached(&w, &args, true);
    assert_eq!(cold["build"]["reused_test_worker"], false);
    let mut changed = args.to_vec();
    changed.extend(["--cases", "7", "--seed", "93"]);
    let hot = cached(&w, &changed, true);
    assert_eq!(hot["build"]["reused_test_worker"], true);
    assert_eq!(hot["tests"][0]["seed"], 93);
    assert_eq!(hot["tests"][0]["cases"], 7);
    assert_ne!(hot["tests"][0]["cached"], true);
    let worker = fs::read_dir(w.path("cache/v1"))
        .unwrap()
        .flatten()
        .find(|file| file.file_name().to_string_lossy().starts_with("worker-"))
        .unwrap();
    fs::write(worker.path(), b"broken").unwrap();
    assert_eq!(
        cached(&w, &args, true)["build"]["reused_test_worker"],
        false
    );
    w.write("worker.keel", &source.replace("return 3", "return 4"));
    let failed = cached(&w, &args, false);
    assert_eq!(failed["build"]["reused_test_worker"], false);
    assert_eq!(failed["status"], "FAILED");
}
