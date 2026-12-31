//! A developer/agent can discover, initialize, inspect, and validate a project
//! using the installed CLI alone, without reading compiler implementation files.
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

const CLI: &str = env!("CARGO_BIN_EXE_keel");
const BEGIN: &str = "<!-- keel:agent-guide:start -->";
const END: &str = "<!-- keel:agent-guide:end -->";
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Work(PathBuf);
impl Work {
    fn new() -> Self {
        for _ in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "keel-agent-workflow-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("test workspace: {e}"),
            }
        }
        panic!("cannot allocate workspace")
    }
    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }
    fn write(&self, relative: &str, contents: &str) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).unwrap()
    }
    fn run(&self, cwd: &str, args: &[&str], offline: bool) -> Output {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let stdout = self.path(&format!("output-{id}"));
        let stderr = self.path(&format!("error-{id}"));
        let mut command = Command::new(CLI);
        command
            .current_dir(self.path(cwd))
            .args(args)
            .stdin(Stdio::null())
            .stdout(fs::File::create(&stdout).unwrap())
            .stderr(fs::File::create(&stderr).unwrap());
        if offline {
            command
                .env("PATH", "")
                .env("CC", "/no-native-toolchain-needed");
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = ChildGuard(command.spawn().unwrap());
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "CLI hung: {args:?}");
            thread::sleep(Duration::from_millis(5));
        };
        Output {
            status,
            stdout: fs::read(stdout).unwrap(),
            stderr: fs::read(stderr).unwrap(),
        }
    }
    fn json(&self, cwd: &str, args: &[&str], success: bool) -> Value {
        self.json_mode(cwd, args, success, false)
    }
    fn json_mode(&self, cwd: &str, args: &[&str], success: bool, offline: bool) -> Value {
        let output = self.run(cwd, args, offline);
        assert_eq!(
            output.status.success(),
            success,
            "{args:?}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stderr.is_empty(),
            "JSON response leaked stderr: {output:?}"
        );
        serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|e| panic!("invalid JSON: {e}: {output:?}"))
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            #[cfg(unix)]
            // SAFETY: this test child is the leader of its isolated process group.
            unsafe {
                libc::kill(-(self.0.id() as i32), libc::SIGKILL);
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn help_is_discoverable_and_init_prints_next_steps() {
    let work = Work::new();
    for (args, expected) in [
        (vec!["--help"], "keel lint"),
        (vec!["init", "--help"], "Create a project"),
        (vec!["help", "test"], "--engine native|reference|both"),
        (
            vec!["agent", "context", "-h"],
            "Versioned offline documentation",
        ),
    ] {
        let output = work.run(".", &args, true);
        assert!(output.status.success());
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(help.contains(expected), "missing {expected}: {help}");
    }
    let output = work.run(".", &["init", "starter"], true);
    assert!(output.status.success());
    let message = String::from_utf8(output.stdout).unwrap();
    assert!(message.contains("Run these commands from"));
    assert!(message.contains("starter"));
    assert!(message.contains("keel test . --engine both"));
    assert!(!work.path("--help").exists());
}

#[test]
fn current_directory_workflow_and_missing_project_guidance() {
    let work = Work::new();
    let missing = work.run(".", &["check"], true);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("keel init"));
    assert_eq!(
        work.json(".", &["init", "--json"], true)["status"],
        "CREATED"
    );
    for args in [
        vec!["check", "--json"],
        vec!["lint", "--deny-warnings", "--json"],
        vec!["fmt", "--check", "--json"],
        vec!["test", "--engine", "both", "--json"],
        vec!["build", "-o", "build/hello", "--json"],
    ] {
        work.json(".", &args, true);
    }
    let run = work.run(".", &["run", "--allow-stdout"], false);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(
        String::from_utf8(run.stdout).unwrap().trim(),
        "Hello from Keel!"
    );
    for args in [
        vec!["check", "--typo"],
        vec!["test", "--engine"],
        vec!["init", "extra", "unexpected"],
        vec!["nonsense", "--help"],
    ] {
        assert!(!work.run(".", &args, true).status.success());
    }
}

#[test]
fn installed_binary_supplies_versioned_references_without_external_tools() {
    let work = Work::new();
    let commands = work.json_mode(".", &["agent", "commands", "--json"], true, true);
    assert_eq!(commands["schema"], 1);
    let catalog = commands["commands"].to_string();
    for command in [
        "keel init",
        "keel agent context",
        "keel check",
        "keel test",
        "keel edit",
        "keel lint",
        "keel fmt",
    ] {
        assert!(catalog.contains(command), "missing {command}");
    }
    for topic in ["language", "collections", "protocol"] {
        let reference = work.json_mode(".", &["agent", "spec", topic, "--json"], true, true);
        assert_eq!(reference["schema"], 1);
        assert_eq!(reference["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(reference["topic"], topic);
        assert!(reference["content"].as_str().unwrap().len() > 500);
        let plain = work.run(".", &["agent", "spec", topic], true);
        assert!(plain.status.success());
        assert_eq!(
            String::from_utf8(plain.stdout).unwrap().trim_end(),
            reference["content"].as_str().unwrap().trim_end()
        );
    }
    let signature = work.json_mode(".", &["api", "list.get", "--json"], true, true);
    assert_eq!(signature["name"], "list.get");
}

#[test]
fn initialize_discover_validate_build_and_run_generated_project() {
    let work = Work::new();
    work.json(".", &["init", "hello", "--json"], true);
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let instructions = work.read(&format!("hello/{name}"));
        assert_eq!(instructions.matches(BEGIN).count(), 1);
        assert_eq!(instructions.matches(END).count(), 1);
        assert!(instructions.contains("keel agent context . --json"));
        assert!(instructions.contains("keel agent spec language"));
        assert!(instructions.contains("UNKNOWN"));
    }
    let context = work.json(
        "hello",
        &["agent", "context", ".", "--symbol", "greet", "--json"],
        true,
    );
    assert!(
        context["language_reference"]
            .as_str()
            .unwrap()
            .contains("read")
    );
    assert_eq!(context["context"]["functions"][0]["name"], "greet");
    assert_eq!(context["incomplete"], false);
    assert!(
        context["project"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["acceptance_protected"] == true)
    );
    work.json("hello", &["fmt", ".", "--check", "--json"], true);
    assert_eq!(
        work.json("hello", &["check", ".", "--json"], true)["status"],
        "CHECKED"
    );
    work.json("hello", &["lint", ".", "--json"], true);
    assert_eq!(
        work.json("hello", &["test", ".", "--engine", "both", "--json"], true)["status"],
        "TESTED"
    );
    assert_eq!(
        work.json("hello", &["build", ".", "-o", "build/app", "--json"], true)["status"],
        "BUILT"
    );
    let output = work.run("hello", &["run", ".", "--allow-stdout"], false);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"Hello from Keel!\n");
    let policy: Value = serde_json::from_str(&work.read("hello/keel.policy.json")).unwrap();
    assert_eq!(policy["stdout"], false);
    assert!(policy["listen"].as_array().unwrap().is_empty());
}

#[test]
fn init_current_directory_preserves_human_guidance_and_unrelated_files() {
    let work = Work::new();
    work.write(
        "existing/AGENTS.md",
        "# Human rules\nKeep our approved acceptance criteria.\n",
    );
    work.write(
        "existing/CLAUDE.md",
        "# Team guidance\nAsk before publishing.\n",
    );
    work.write("existing/.gitignore", "# Existing ignores\nprivate-data/\n");
    work.write("existing/notes.txt", "do not touch\n");
    work.json("existing", &["init", ".", "--json"], true);
    assert!(
        work.read("existing/AGENTS.md")
            .starts_with("# Human rules\nKeep our approved acceptance criteria.\n")
    );
    assert!(
        work.read("existing/CLAUDE.md")
            .starts_with("# Team guidance\nAsk before publishing.\n")
    );
    assert!(work.read("existing/.gitignore").contains("private-data/"));
    assert_eq!(work.read("existing/notes.txt"), "do not touch\n");
}

#[test]
fn reinit_updates_only_managed_blocks_and_is_idempotent() {
    let work = Work::new();
    work.json(".", &["init", "app", "--json"], true);
    let paths = [
        "src/main.keel",
        "tests/acceptance.keel",
        "keel.json",
        "keel.policy.json",
    ];
    let original: Vec<_> = paths
        .iter()
        .map(|p| work.read(&format!("app/{p}")))
        .collect();
    for filename in ["AGENTS.md", "CLAUDE.md"] {
        work.write(
            &format!("app/{filename}"),
            &format!("Human prefix 🌊\n{BEGIN}\nStale generated guidance\n{END}\nHuman suffix\n"),
        );
    }
    work.json("app", &["init", ".", "--json"], true);
    for filename in ["AGENTS.md", "CLAUDE.md"] {
        let content = work.read(&format!("app/{filename}"));
        assert!(content.starts_with("Human prefix 🌊\n"));
        assert!(content.ends_with("\nHuman suffix\n"));
        assert!(!content.contains("Stale generated guidance"));
        assert_eq!(content.matches(BEGIN).count(), 1);
        assert_eq!(content.matches(END).count(), 1);
    }
    let guidance = [work.read("app/AGENTS.md"), work.read("app/CLAUDE.md")];
    work.json("app", &["init", ".", "--json"], true);
    assert_eq!(
        guidance,
        [work.read("app/AGENTS.md"), work.read("app/CLAUDE.md")]
    );
    for (path, content) in paths.iter().zip(original) {
        assert_eq!(
            work.read(&format!("app/{path}")),
            content,
            "reinit changed {path}"
        );
    }
}

#[test]
fn init_preflights_conflicting_source_before_writing_scaffold() {
    let work = Work::new();
    for (name, conflict) in [
        ("entry", "src/main.keel"),
        ("tests", "tests/acceptance.keel"),
    ] {
        work.write(
            &format!("{name}/{conflict}"),
            "existing source must survive\n",
        );
        work.write(&format!("{name}/AGENTS.md"), "Human instructions\n");
        work.json(name, &["init", ".", "--json"], false);
        assert_eq!(
            work.read(&format!("{name}/{conflict}")),
            "existing source must survive\n"
        );
        assert_eq!(
            work.read(&format!("{name}/AGENTS.md")),
            "Human instructions\n"
        );
        assert!(!work.path(&format!("{name}/keel.json")).exists());
        assert!(!work.path(&format!("{name}/keel.policy.json")).exists());
        assert!(!work.path(&format!("{name}/CLAUDE.md")).exists());
    }
}

#[test]
fn ambiguous_managed_markers_are_rejected_without_partial_instruction_updates() {
    let work = Work::new();
    for (index, invalid) in [
        format!("Human\n{BEGIN}\nmissing end\n"),
        format!("{BEGIN}\none\n{END}\n{BEGIN}\ntwo\n{END}\n"),
        format!("{BEGIN}\n{BEGIN}\n{END}\n{END}\n"),
    ]
    .iter()
    .enumerate()
    {
        let root = format!("invalid-{index}");
        work.write(&format!("{root}/AGENTS.md"), "Human rules\n");
        work.write(&format!("{root}/CLAUDE.md"), invalid);
        work.json(&root, &["init", ".", "--json"], false);
        assert_eq!(work.read(&format!("{root}/AGENTS.md")), "Human rules\n");
        assert_eq!(work.read(&format!("{root}/CLAUDE.md")), *invalid);
        assert!(!work.path(&format!("{root}/keel.json")).exists());
    }
}

#[test]
fn agent_context_supports_bootstrap_focused_budget_and_revision_bound_edits() {
    let work = Work::new();
    let bootstrap = work.json_mode(".", &["agent", "context", "--json"], true, true);
    assert!(bootstrap["project"].is_null());
    assert!(!bootstrap["language_reference"].as_str().unwrap().is_empty());
    assert!(bootstrap["unsupported"].as_array().unwrap().len() >= 3);
    work.write("app.keel", "pub fn answer() -> Text { return \"🌊 wrong\" }\nfn unrelated() -> Int { return 7 }\ntest \"approved\" { assert answer() == \"🌊 right\" }\n");
    let full = work.json_mode(
        ".",
        &[
            "agent", "context", "app.keel", "--symbol", "answer", "--json",
        ],
        true,
        true,
    );
    assert_eq!(full["context"]["functions"].as_array().unwrap().len(), 1);
    assert_eq!(full["context"]["functions"][0]["target"], "fn:answer");
    let short = work.json_mode(
        ".",
        &[
            "agent",
            "context",
            "app.keel",
            "--symbol",
            "answer",
            "--max-chars",
            "9",
            "--json",
        ],
        true,
        true,
    );
    assert_eq!(short["incomplete"], true);
    assert_eq!(
        short["context"]["functions"][0]["source"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        9
    );
    assert_eq!(short["context"]["revision"], full["context"]["revision"]);
    work.write("edit.json", &json!({"base_revision":full["context"]["revision"],"target":"fn:answer","operation":"replace_body","source":"{ return \"🌊 right\" }","run":"affected_checks_and_tests"}).to_string());
    assert_eq!(
        work.json(
            ".",
            &["edit", "app.keel", "--request", "edit.json", "--json"],
            true
        )["status"],
        "APPLIED"
    );
    assert_eq!(
        work.json(
            ".",
            &["test", "app.keel", "--engine", "both", "--json"],
            true
        )["status"],
        "TESTED"
    );
}

#[test]
fn context_preserves_offline_reference_when_project_has_static_errors() {
    let work = Work::new();
    work.write("broken.keel", "fn answer() -> Int { return true }");
    let context = work.json_mode(
        ".",
        &["agent", "context", "broken.keel", "--json"],
        false,
        true,
    );
    assert_eq!(context["status"], "FAILED");
    assert!(
        context["language_reference"]
            .as_str()
            .unwrap()
            .contains("Int")
    );
    assert_eq!(
        context["diagnostics"]["diagnostics"][0]["kind"],
        "type_mismatch"
    );
    assert!(
        Path::new(
            context["diagnostics"]["diagnostics"][0]["file"]
                .as_str()
                .unwrap()
        )
        .ends_with("broken.keel")
    );
    let human = work.run(".", &["agent", "context", "broken.keel"], true);
    assert!(!human.status.success());
    let human_text = String::from_utf8(human.stdout).unwrap();
    assert!(human_text.contains("type_mismatch"));
    assert!(human_text.contains("language_reference"));
    for args in [
        vec!["agent", "context", "--symbol", "answer", "--json"],
        vec!["agent", "context", "broken.keel", "--unknown", "--json"],
        vec!["agent", "spec", "not-a-topic", "--json"],
        vec!["agent", "commands", "unexpected", "--json"],
    ] {
        work.json_mode(".", &args, false, true);
    }
}

#[test]
fn context_retains_bootstrap_help_when_project_file_does_not_parse() {
    let work = Work::new();
    work.json(".", &["init", "broken-project", "--json"], true);
    work.write(
        "broken-project/src/main.keel",
        "fn greet() -> Text { return",
    );
    let context = work.json_mode(
        "broken-project",
        &["agent", "context", ".", "--json"],
        false,
        true,
    );
    assert_eq!(context["status"], "FAILED");
    assert_eq!(context["version"], env!("CARGO_PKG_VERSION"));
    assert!(
        context["language_reference"]
            .as_str()
            .unwrap()
            .contains("Syntax")
    );
    assert_eq!(context["diagnostics"]["kind"], "project_load");
    assert!(
        context["diagnostics"]["message"]
            .as_str()
            .unwrap()
            .contains("main.keel")
    );
}

#[test]
fn compact_inspection_and_planning_are_offline_and_revision_bound() {
    let work = Work::new();
    work.json(".", &["init", "app", "--json"], true);
    let full = work.json_mode("app", &["agent", "context", ".", "--json"], true, true);
    let small = work.json_mode(
        "app",
        &["agent", "context", ".", "--compact", "--json"],
        true,
        true,
    );
    assert_eq!(small["revision"], full["context"]["revision"]);
    assert!(small.to_string().len() * 4 < full.to_string().len());
    assert_eq!(small["function_count"], 2);
    assert_eq!(small["test_count"], 1);
    let focused = work.json_mode(
        "app",
        &[
            "agent",
            "context",
            ".",
            "--compact",
            "--symbol",
            "greet",
            "--max-chars",
            "3",
            "--json",
        ],
        true,
        true,
    );
    assert_eq!(focused["affected_tests"], json!(["greeting"]));
    assert_eq!(
        focused["function"]["source"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        3
    );
    assert_eq!(focused["incomplete"], true);
    let plan = work.json_mode(
        "app",
        &["test", "--list", "--affected-by", "greet", "--json"],
        true,
        true,
    );
    assert_eq!(plan["status"], "PLANNED");
    assert_eq!(plan["executed"], 0);
    assert_eq!(plan["tests"][0]["name"], "greeting");
    let none = work.json_mode(
        "app",
        &["test", "--list", "--filter", "missing", "--json"],
        false,
        true,
    );
    assert_eq!(none["status"], "UNKNOWN");
    work.json_mode(
        "app",
        &["test", "--list", "--cases", "1", "--json"],
        false,
        true,
    );
    let refs = work.json_mode(
        ".",
        &["agent", "search", "list.count", "--json"],
        true,
        true,
    );
    assert!(refs["matches"].as_u64().unwrap() > 0);
    work.json_mode(".", &["agent", "search", "--json"], false, true);
}

#[test]
fn verification_requires_the_whole_fresh_suite_and_keeps_failures() {
    let work = Work::new();
    work.json(".", &["init", "app", "--json"], true);
    let args = ["verify", "--summary", "--json"];
    let good = work.json("app", &args, true);
    assert_eq!(good["status"], "TESTED");
    assert_eq!(good["summary"]["passed"], 1);
    assert_eq!(good["differential"]["reference"]["summary"]["passed"], 1);
    assert_eq!(good["summary"]["cached"], 0);
    assert_eq!(good["tests"], json!([]));
    for flag in ["--filter", "--reuse-tests", "--engine", "--incremental"] {
        work.json("app", &["verify", flag, "--json"], false);
    }
    work.write(
        "app/tests/acceptance.keel",
        "test \"fails\" { assert 1 == 2 }\n",
    );
    let failed = work.json("app", &args, false);
    assert_eq!(failed["tests"][0]["name"], "fails");
    assert!(failed["tests"][0]["failure"].is_object());
    work.write("app/tests/acceptance.keel", "");
    let empty = work.json("app", &args, false);
    assert_eq!(empty["status"], "UNKNOWN");
    work.write(
        "app/tests/acceptance.keel",
        "    test \"format\" { assert true }\n",
    );
    let dirty = work.json_mode("app", &args, false, true);
    assert_eq!(dirty["executed"], 0);
    assert_eq!(dirty["format_required"].as_array().unwrap().len(), 1);
}

#[test]
fn package_previews_reject_drift_and_leave_inputs_intact() {
    let work = Work::new();
    work.json(".", &["init", "app", "--json"], true);
    let lib = "package tally { pub fn total(xs: read List<Int>) -> Int { return list.sum(xs) } }\n";
    work.write("app/vendor/tally.keel", lib);
    let old = work.read("app/keel.json");
    let preview = work.json_mode(
        "app",
        &[
            "pkg",
            "add",
            "tally",
            "vendor/tally.keel",
            "--dry-run",
            "--json",
        ],
        true,
        true,
    );
    assert_eq!(preview["status"], "PREVIEW");
    assert_eq!(work.read("app/keel.json"), old);
    assert!(!work.path("app/keel.lock").exists());
    work.json(
        "app",
        &["pkg", "add", "tally", "../outside.keel", "--json"],
        false,
    );
    work.json(
        "app",
        &["pkg", "add", "wrong", "vendor/tally.keel", "--json"],
        false,
    );
    let added = work.json(
        "app",
        &["pkg", "add", "tally", "vendor/tally.keel", "--json"],
        true,
    );
    assert_eq!(added["after"], preview["after"]);
    let lock = work.read("app/keel.lock");
    work.write(
        "app/vendor/tally.keel",
        &format!("{lib}// reviewed change\n"),
    );
    work.json("app", &["pkg", "add", "stats", "--json"], false);
    work.json("app", &["check", "--json"], false);
    let changed = work.json(
        "app",
        &["pkg", "update", "tally", "--dry-run", "--json"],
        true,
    );
    assert_ne!(changed["before"], changed["after"]);
    assert_eq!(work.read("app/keel.lock"), lock);
    work.json("app", &["pkg", "update", "tally", "--json"], true);
    work.json("app", &["pkg", "remove", "tally", "--json"], true);
    assert!(work.path("app/vendor/tally.keel").is_file());
    let mut config: Value = serde_json::from_str(&old).unwrap();
    config["toolchain"] = json!("999.0.0");
    work.write("app/keel.json", &config.to_string());
    assert!(
        work.json("app", &["check", "--json"], false)["message"]
            .as_str()
            .unwrap()
            .contains("toolchain_mismatch")
    );
}

#[test]
fn bundled_packages_are_pinned_searchable_and_checked_by_both_engines() {
    let work = Work::new();
    let found = work.json_mode(".", &["pkg", "search", "median", "--json"], true, true);
    assert_eq!(found["catalog"][0]["name"], "stats");
    work.json(".", &["init", "app", "--json"], true);
    for name in ["ordered", "stats"] {
        work.json_mode(
            ".",
            &["pkg", "add", name, "--project", "app", "--json"],
            true,
            true,
        );
    }
    work.write(
        "app/tests/acceptance.keel",
        r#"test "use packages" {
    let xs = [3, 2, 3, 1]
    assert stats.min(xs) == option.some(1)
    assert stats.max(xs) == option.some(3)
    assert stats.lower_median(xs) == option.some(2)
    assert stats.min([]) == option.none()
    assert stats.lower_median([]) == option.none()
    let unique = ordered.unique(xs)
    assert unique == [1, 2, 3]
    assert ordered.contains(unique, 3)
    assert !ordered.contains(unique, 4)
    assert ordered.frequency([1, 2, 2, 3], 2) == 2
    assert xs == [3, 2, 3, 1]
}
"#,
    );
    let why = work.json_mode("app", &["pkg", "why", "stats", "--json"], true, true);
    assert_eq!(why["packages"][0]["used_by"], json!(["test:use packages"]));
    work.json("app", &["verify", "--json"], true);
    let original = work.read("app/keel.lock");
    work.json("app", &["pkg", "remove", "stats", "--json"], false);
    assert_eq!(original, work.read("app/keel.lock"));
}

#[test]
fn native_benchmark_has_a_budget_and_denies_host_access() {
    let work = Work::new();
    work.json(".", &["init", "app", "--json"], true);
    let measured = work.json("app", &["bench", "--samples", "2", "--json"], true);
    assert_eq!(measured["samples_us"].as_array().unwrap().len(), 2);
    assert_eq!(measured["status"], "MEASURED");
    assert_eq!(measured["agent_efficiency"], "UNKNOWN");
    assert_eq!(
        measured["stdout_sha256"],
        "ea2e7f6c473807bdb504b6007a4ba8223247d9e677396dbdf355ebc9a2dce07e"
    );
    let exceeded = work.json(
        "app",
        &["bench", "--samples", "1", "--max-median-us", "0", "--json"],
        false,
    );
    assert_eq!(exceeded["status"], "FAILED");
    work.json_mode("app", &["bench", "--samples", "0", "--json"], false, true);
    work.write("host.keel", "fn main() effects { env.read } {}\n");
    let denied = work.json_mode(".", &["bench", "host.keel", "--json"], false, true);
    assert!(denied["message"].as_str().unwrap().contains("io.stdout"));
}

#[test]
fn workspace_results_keep_success_failure_and_missing_evidence_separate() {
    let work = Work::new();
    for name in ["one", "two"] {
        work.json(".", &["init", name, "--json"], true);
    }
    let verify = ["verify", "--workspace", "--summary", "--json"];
    let manifest = "keel.workspace.json";
    work.write(manifest, r#"{"schema":1,"members":["one","two"]}"#);
    assert_eq!(
        work.json(".", &verify, true)["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    work.write("one/tests/acceptance.keel", "");
    let unknown = work.json(".", &verify, false);
    assert_eq!(unknown["status"], "UNKNOWN");
    assert_eq!(unknown["members"][1]["result"]["status"], "TESTED");
    work.write("two/src/main.keel", "fn broken(");
    let bad = work.json(".", &verify, false);
    assert_eq!(bad["status"], "FAILED");
    assert_eq!(bad["members"][0]["result"]["status"], "UNKNOWN");
    for names in [json!([]), json!(["one", "./one"]), json!(["../outside"])] {
        work.write(manifest, &json!({"schema":1,"members":names}).to_string());
        work.json_mode(".", &verify, false, true);
    }
}

#[test]
fn local_graph_resolution_pins_all_files_and_respects_grants_and_scope() {
    let w = Work::new();
    w.json(".", &["init", "app", "--json"], true);
    let package = r#"{"schema":1,"name":"score","sources":["vendor/count.keel","vendor/first.keel"],"dependencies":{"metrics":"vendor/metrics.keel"}}"#;
    w.write("app/score.package.json", package);
    w.write(
        "app/vendor/count.keel",
        "fn count(x:Int)->Int{return metrics.double(x)}",
    );
    w.write(
        "app/vendor/first.keel",
        "pub fn first(x:Int)->Int{return count(x)+1}",
    );
    let lib = "package metrics {pub fn double(x:Int)->Int{return x*2}}";
    w.write("app/vendor/metrics.keel", lib);
    let add = ["pkg", "add", "score", "score.package.json", "--json"];
    let plan = w.json("app", &add, true);
    assert_eq!(plan["changes"].as_array().unwrap().len(), 2);
    let why = w.json("app", &["pkg", "why", "metrics", "--json"], true);
    assert_eq!(why["packages"][0]["required_by"], json!(["score"]));
    assert_eq!(why["packages"][0]["direct"], false);
    w.write(
        "app/tests/acceptance.keel",
        "test \"score\" { assert score.first(2)==5 }\n",
    );
    w.json("app", &["test", "--engine", "both", "--json"], true);
    w.write("app/vendor/metrics.keel", &format!("{lib}\n"));
    w.json("app", &["check", "--json"], false);
    w.json("app", &["pkg", "update", "score", "--json"], false);
    w.json("app", &["pkg", "update", "metrics", "--json"], true);
    let lock = w.read("app/keel.lock");
    w.write(
        "app/score.package.json",
        &package.replace(
            "\"metrics\":\"vendor/metrics.keel\"",
            "\"score\":\"score.package.json\"",
        ),
    );
    w.json("app", &["lock", "--json"], false);
    assert_eq!(lock, w.read("app/keel.lock"));
    w.write("app/score.package.json", package);
    w.write("app/keel.json",r#"{"schema":1,"name":"app","entry":"src/main.keel","tests":["tests/acceptance.keel"],"test_dependencies":{"score":"score.package.json"},"package_grants":{}}"#);
    w.json("app", &["lock", "--json"], true);
    w.write("app/src/main.keel", "fn main(){ score.first(2) }");
    w.json("app", &["check", "--json"], false);
    w.write("app/src/main.keel", "fn main(){}");
    w.write("app/vendor/metrics.keel","package metrics {pub fn double(x:Int)->Int{return x*2} fn privileged() effects {env.read} {}}");
    let error = w.json("app", &["lock", "--json"], false);
    assert!(error.to_string().contains("package_grant"), "{error}");
}

#[test]
fn function_measurements_check_each_result_and_refuse_effects() {
    let w = Work::new();
    w.write("math.keel", "pub fn double(n:Int)->Int{return n*2}");
    let mut args = [
        "bench",
        "math.keel",
        "--function",
        "double",
        "--input",
        "-5",
        "--expect",
        "-10",
        "--iterations",
        "50",
        "--samples",
        "2",
        "--json",
    ];
    let report = w.json(".", &args, true);
    assert_eq!(report["iterations_per_sample"], 50);
    assert_eq!(report["samples_us"].as_array().unwrap().len(), 2);
    args[7] = "-9";
    assert_eq!(w.json(".", &args, false)["status"], "FAILED");
    w.write(
        "math.keel",
        "pub fn double(n:Int)->Int effects {env.read} {return n*2}",
    );
    w.json(".", &args, false);
    w.write(
        "math.keel",
        "fn main() effects {io.stdout} {io.println(\"no\")}",
    );
    w.json(".", &["build", "math.keel", "--pgo", "--json"], false);
}

#[test]
fn agents_can_select_local_versions_and_inspect_a_type() {
    let w = Work::new();
    w.write(
        "app.keel",
        "struct Pair<A,B>{a:A,b:B} fn main(){let pair=Pair<Int,Bool>(1,true)}",
    );
    let selector = format!("+{}", env!("CARGO_PKG_VERSION"));
    let report = w.json_mode(
        ".",
        &[
            &selector,
            "agent",
            "context",
            "app.keel",
            "--compact",
            "--symbol",
            "Pair<Int,Bool>",
            "--json",
        ],
        true,
        true,
    );
    assert_eq!(
        report["type"]["members"],
        json!([["a", "Int"], ["b", "Bool"]])
    );
    w.json(".", &["+../local", "check", "app.keel", "--json"], false);
    w.json(
        ".",
        &[&selector, &selector, "check", "app.keel", "--json"],
        false,
    );
}
