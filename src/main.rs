mod agent;
#[cfg(test)]
mod audit_tests;
mod bench;
mod cache;
mod check;
mod cli;
mod dependencies;
mod eval;
mod files;
mod format;
mod generate;
mod impact;
mod lint;
mod native;
mod packages;
mod process;
mod project;
mod service;
mod stdlib;
mod syntax;
mod terminal;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tooling_tests;
mod verify;
mod wasm;

use check::Analysis;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use syntax::{Diagnostic, Program};

type Result<T> = std::result::Result<T, String>;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Result<Self> {
        for _ in 0..100 {
            let path = env::temp_dir().join(format!(
                "keel-{}-{}",
                std::process::id(),
                TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
            let mut dir = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                dir.mode(0o700);
            }
            match dir.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("could not allocate temporary build directory".into())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn revision(source: &str) -> String {
    // Stable content identity, not an artifact signature or security hash.
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in source.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("r{hash:016x}")
}
fn diagnostic_value(source: &str, d: Diagnostic) -> Value {
    json!({"status":"FAILED","revision":revision(source),"diagnostics":[d]})
}
fn checked(source: &str) -> std::result::Result<(Program, Analysis), Value> {
    checked_with_previous(source, None)
}
fn checked_with_previous(
    source: &str,
    previous: Option<check::Previous<'_>>,
) -> std::result::Result<(Program, Analysis), Value> {
    let program = syntax::parse(source).map_err(|d| diagnostic_value(source, d))?;
    let analysis =
        check::check(source, &program, previous).map_err(|d| diagnostic_value(source, d))?;
    Ok((program, analysis))
}
fn report(value: &Value, json_output: bool) {
    terminal::report(value, json_output, None);
}

fn native_flags() -> Result<&'static [&'static str]> {
    match env::var("KEEL_NATIVE_PROFILE").as_deref() {
        Ok("dev") => Ok(&["-std=c11", "-O0", "-ffp-contract=off"]),
        Ok("speed") => Ok(&["-std=c11", "-O3", "-flto", "-ffp-contract=off"]),
        Ok("size") => Ok(&["-std=c11", "-Os", "-flto", "-ffp-contract=off"]),
        Err(env::VarError::NotPresent) | Ok("release") => {
            Ok(&["-std=c11", "-O2", "-g", "-ffp-contract=off"])
        }
        _ => Err("KEEL_NATIVE_PROFILE must be dev, release, speed or size".into()),
    }
}

fn native_libraries(command: &mut Command, analysis: &Analysis, tests: bool) -> Result<()> {
    command.arg("-pthread");
    let mut packages = Vec::new();
    if !tests
        && [
            "http.get",
            "http.post_json",
            "http.post_json_timeout",
            "websocket.exchange",
        ]
        .iter()
        .any(|n| native::uses_builtin(analysis, n))
    {
        packages.push("libcurl");
    }
    if native::uses_builtin(analysis, "xml.text") {
        packages.push("libxml-2.0");
    }
    if !packages.is_empty() {
        let output = Command::new("pkg-config")
            .args(["--cflags", "--libs"])
            .args(&packages)
            .output()
            .map_err(|_| {
                format!(
                    "native adapter requires pkg-config and development libraries: {}",
                    packages.join(", ")
                )
            })?;
        if !output.status.success() {
            return Err(format!(
                "native adapter requires development libraries: {} (pkg-config failed)",
                packages.join(", ")
            ));
        }
        let flags =
            String::from_utf8(output.stdout).map_err(|_| "pkg-config returned non-UTF-8")?;
        command.args(flags.split_whitespace());
    }
    Ok(())
}
fn compile(
    program: &Program,
    analysis: &Analysis,
    tests: bool,
    output: &Path,
    emit_c: Option<&str>,
) -> Result<()> {
    compile_mode(program, analysis, tests, output, emit_c, false)
}
fn compile_mode(
    program: &Program,
    analysis: &Analysis,
    tests: bool,
    output: &Path,
    emit_c: Option<&str>,
    profile: bool,
) -> Result<()> {
    let source = if profile {
        native::modules(program, analysis, tests)
            .profile(program)
            .single()
    } else {
        native::emit(program, analysis, tests)
    };
    compile_source(&source, analysis, tests, output, emit_c, None)
}

// Training is opt-in and only uses a checked pure entry point. Keep the raw
// profile and generated executable in the private build directory.
fn compile_source(
    source: &str,
    analysis: &Analysis,
    tests: bool,
    output: &Path,
    emit_c: Option<&str>,
    train_ms: Option<u64>,
) -> Result<()> {
    let temporary = Temp::new()?;
    let cpath = temporary.0.join("program.c");
    fs::write(&cpath, source).map_err(|e| e.to_string())?;
    if let Some(path) = emit_c {
        files::atomic_write(Path::new(path), source.as_bytes(), None)?;
    }
    let target = temporary.0.join("program");
    let build = |flag: Option<&str>| -> Result<()> {
        let mut cc = Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()));
        cc.args(native_flags()?);
        if let Some(flag) = flag {
            cc.arg(flag);
        }
        cc.arg(&cpath).arg("-o").arg(&target);
        native_libraries(&mut cc, analysis, tests)?;
        run_compiler(&mut cc, build_timeout()?)
    };
    if let Some(limit) = train_ms {
        build(Some("-fprofile-instr-generate"))?;
        let raw = temporary.0.join("training.profraw");
        let profile = temporary.0.join("training.profdata");
        let result = process::capture(
            Command::new(&target)
                .env_clear()
                .current_dir(&temporary.0)
                .env("LLVM_PROFILE_FILE", &raw),
            limit,
            256,
        )?;
        if !result.status.success() || result.timed_out || result.truncated {
            return Err(format!(
                "profile training failed or timed out: {}",
                result.stderr
            ));
        }
        let mut tool = if cfg!(target_os = "macos") {
            let mut cmd = Command::new("xcrun");
            cmd.arg("llvm-profdata");
            cmd
        } else {
            Command::new("llvm-profdata")
        };
        run_compiler(
            tool.arg("merge").arg(&raw).arg("-o").arg(&profile),
            build_timeout()?,
        )?;
        build(Some(&format!("-fprofile-instr-use={}", profile.display())))?;
    } else {
        build(None)?;
    }
    publish(&target, output)
}
fn build_timeout() -> Result<u64> {
    let timeout = env::var("KEEL_BUILD_TIMEOUT_MS")
        .ok()
        .map(|v| {
            v.parse::<u64>()
                .map_err(|_| "invalid KEEL_BUILD_TIMEOUT_MS")
        })
        .transpose()?
        .unwrap_or(30_000);
    if !(1..=300_000).contains(&timeout) {
        return Err("KEEL_BUILD_TIMEOUT_MS must be 1..300000".into());
    }
    Ok(timeout)
}
fn run_compiler(command: &mut Command, timeout: u64) -> Result<()> {
    let result = process::capture(command, timeout, 2048)?;
    if result.timed_out {
        return Err(format!(
            "compiler_execution_limit: native compiler exceeded {timeout} ms"
        ));
    }
    if !result.status.success() {
        return Err(format!(
            "native backend failed (compiler defect or unsupported host): {}",
            result.stderr
        ));
    }
    Ok(())
}
fn publish(target: &Path, output: &Path) -> Result<()> {
    files::atomic_write(
        output,
        &fs::read(target).map_err(|e| e.to_string())?,
        Some(
            fs::metadata(target)
                .map_err(|e| e.to_string())?
                .permissions(),
        ),
    )?;
    Ok(())
}
#[derive(Clone)]
struct TestOptions {
    cases: usize,
    seed: u64,
    timeout_ms: u64,
    replay: Option<i64>,
    trace: bool,
    incremental: bool,
    profile: Option<eval::Counter>,
    input: Option<Value>,
    explicit_cases: bool,
    shrink: bool,
    memory_mib: u64,
    budget_ms: u64,
}
fn run_worker(
    binary: &Path,
    index: usize,
    options: &TestOptions,
    value: Option<i64>,
) -> Result<(String, Option<Value>)> {
    let arg = value
        .map(|v| v.to_string())
        .unwrap_or_else(|| "auto".into());
    worker(binary, index, options, arg.as_ref(), false)
}
fn worker(
    binary: &Path,
    index: usize,
    options: &TestOptions,
    arg: &std::ffi::OsStr,
    structured: bool,
) -> Result<(String, Option<Value>)> {
    let mut command = Command::new(binary);
    command
        .args([
            index.to_string(),
            options.seed.to_string(),
            options.cases.to_string(),
        ])
        .arg(arg);
    let output = process::capture(&mut command, options.timeout_ms, options.memory_mib)?;
    if output.timed_out {
        return Ok((
            "UNKNOWN".into(),
            Some(json!({"kind":"execution_limit","timeout_ms":options.timeout_ms})),
        ));
    }
    if output.status.success() {
        let info = if structured {
            Some(
                serde_json::from_str(output.stderr.trim())
                    .map_err(|_| "invalid structured test evidence")?,
            )
        } else {
            None
        };
        return Ok(("TESTED".into(), info));
    }
    let failure = output.stderr
                .lines()
                .rev()
                .find_map(|line| serde_json::from_str::<Value>(line).ok())
                .unwrap_or_else(
                    || json!({"kind":"worker_failure","exit_code":output.status.code(),"message":output.stderr,"truncated":output.truncated}),
                );
    let state = match failure["kind"].as_str() {
        Some(
            "hole_reached"
            | "permission_denied_net"
            | "permission_denied_stdout"
            | "permission_denied_connect"
            | "permission_denied_fs"
            | "permission_denied_write"
            | "permission_denied_exec"
            | "permission_denied_clock"
            | "permission_denied_env",
        ) => "BLOCKED",
        Some(
            "allocation_failed"
            | "allocation_limit"
            | "resource_limit"
            | "thread_start_failed"
            | "thread_join_failed",
        ) => "UNKNOWN",
        _ => "FAILED",
    };
    Ok((state.into(), Some(failure)))
}
fn run_tests(
    source: &str,
    program: &Program,
    analysis: &Analysis,
    options: &TestOptions,
) -> Result<Value> {
    if options.replay.is_some()
        && (program.tests.len() != 1 || program.tests[0].generator.is_none())
    {
        return Err(
            "--value replay must select exactly one property; use --filter with its full name"
                .into(),
        );
    }
    let temporary = Temp::new()?;
    let binary = temporary.0.join("tests");
    let mut build = None;
    if !program.tests.is_empty() {
        if options.incremental {
            build = Some(cache::compile(
                program, analysis, true, &binary, None, false,
            )?);
        } else {
            compile(program, analysis, true, &binary, None)?;
        }
    }
    let mut results = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(options.budget_ms);
    for (index, test) in program.tests.iter().enumerate() {
        if Instant::now() >= deadline {
            results.push(json!({"name":test.name,"status":"UNKNOWN","cases":0,"failure":{"kind":"suite_execution_limit","budget_ms":options.budget_ms}}));
            continue;
        }
        if !test.inputs.is_empty() {
            results.push(generate::run(
                source,
                program,
                index,
                options,
                deadline,
                Some(&binary),
            )?);
            continue;
        }
        let mut bounded = options.clone();
        bounded.timeout_ms = options
            .timeout_ms
            .min(
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64,
            )
            .max(1);
        if let (Some(v), Some((_, min, max))) = (options.replay, &test.generator)
            && (v < *min || v > *max)
        {
            return Err(format!(
                "replay value {v} is outside [{min}, {max}] for '{}'",
                test.name
            ));
        }
        let (status, mut failure) = run_worker(&binary, index, &bounded, options.replay)?;
        let mut attempts = 0;
        let mut shrunk = false;
        if options.shrink
            && status == "FAILED"
            && options.replay.is_none()
            && let (Some(f), Some((_, min, max))) = (&failure, &test.generator)
            && let Some(original) = f.get("value").and_then(Value::as_i64)
        {
            let mut best = original;
            let expected_kind = f["kind"].clone();
            let expected_offset = f["offset"].clone();
            let mut seen = BTreeSet::new();
            seen.insert(best);
            while attempts < 32 && Instant::now() < deadline {
                let candidates = [
                    0,
                    best / 2,
                    if best > 0 {
                        best - 1
                    } else {
                        best.saturating_add(1)
                    },
                    *min,
                    *max,
                ];
                let mut improved = false;
                for candidate in candidates {
                    if attempts >= 32 || Instant::now() >= deadline {
                        break;
                    }
                    if candidate < *min
                        || candidate > *max
                        || candidate.unsigned_abs() >= best.unsigned_abs()
                        || !seen.insert(candidate)
                    {
                        continue;
                    }
                    attempts += 1;
                    bounded.timeout_ms = options
                        .timeout_ms
                        .min(
                            deadline
                                .saturating_duration_since(Instant::now())
                                .as_millis() as u64,
                        )
                        .max(1);
                    let (state, evidence) = run_worker(&binary, index, &bounded, Some(candidate))?;
                    if state == "FAILED"
                        && evidence.as_ref().is_some_and(|e| {
                            e["kind"] == expected_kind && e["offset"] == expected_offset
                        })
                    {
                        best = candidate;
                        failure = evidence;
                        shrunk = true;
                        improved = true;
                        break;
                    }
                }
                if !improved {
                    break;
                }
            }
        }
        let mut result = json!({"name":test.name,"status":status,"cases":if test.generator.is_some() { if options.replay.is_some(){1}else{options.cases} }else{1},"seed":options.seed,"case_count_is_budget":status!="TESTED"});
        if !test.fixtures.is_empty() {
            result["fixtures"] = json!(test.fixtures);
        }
        if let Some(start) = test.clock_start_ms {
            result["clock_start_ms"] = json!(start);
        }
        if let Some(mut failure) = failure {
            if let Some(offset) = failure.get("offset").and_then(Value::as_u64) {
                let loc = Diagnostic::new(source, offset as usize, "", "");
                failure["line"] = json!(loc.line);
                failure["column"] = json!(loc.column);
            }
            failure["shrink_attempts"] = json!(attempts);
            failure["shrunk"] = json!(shrunk);
            if failure["has_value"] == true {
                failure["replay"] =
                    json!({"test":test.name,"value":failure["value"],"revision":revision(source)});
            }
            result["failure"] = failure;
        }
        results.push(result);
    }
    let state = if results.is_empty() {
        "UNKNOWN"
    } else if results.iter().any(|r| r["status"] == "FAILED") {
        "FAILED"
    } else if results.iter().any(|r| r["status"] == "UNKNOWN") {
        "UNKNOWN"
    } else if results.iter().any(|r| r["status"] == "BLOCKED") {
        "BLOCKED"
    } else {
        "TESTED"
    };
    let mut report = json!({"status":state,"revision":revision(source),"tests":results,"assurance":"TESTED means only the recorded cases passed; contracts are ENFORCED at runtime, never PROVEN","holes":analysis.holes,"limits":{"suite_ms":options.budget_ms,"worker_ms":options.timeout_ms,"memory_mib":options.memory_mib,"memory_enforced":cfg!(target_os="linux") && options.memory_mib>0}});
    if let Some(build) = build {
        report["build"] = build;
    }
    Ok(report)
}
fn test_engine(
    source: &str,
    program: &Program,
    analysis: &Analysis,
    args: &[String],
) -> Result<Value> {
    let options = test_options(args)?;
    let selection = impact::select(source, program, analysis, args)?;
    let (program, analysis) = selection
        .as_ref()
        .map_or((program, analysis), |s| (&s.program, &s.analysis));
    if options.input.is_some()
        && (options.replay.is_some()
            || program.tests.len() != 1
            || program.tests[0].inputs.is_empty())
    {
        return Err("--input needs exactly one structured property or model and cannot combine with --value".into());
    }
    let engine = option(args, "--engine")?;
    let engine = engine
        .as_deref()
        .unwrap_or(if options.trace { "reference" } else { "native" });
    if options.trace && (engine == "native" || program.tests.len() != 1) {
        return Err(
            "--trace needs exactly one selected test and the reference or both engine".into(),
        );
    }
    if options.incremental && engine == "reference" {
        return Err("--incremental needs a native engine".into());
    }
    if args.iter().any(|a| a == "--list") {
        let tests=program.tests.iter().map(|t|json!({"name":t.name,"offset":t.at,"fixtures":t.fixtures,"clock":t.clock_start_ms,"kind":if t.paths.is_some(){"model"}else if t.generator.is_some()||!t.inputs.is_empty(){"property"}else{"example"}})).collect::<Vec<_>>();
        return Ok(
            json!({"status":if !analysis.holes.is_empty(){"INCOMPLETE"}else if tests.is_empty(){"UNKNOWN"}else{"PLANNED"},"revision":revision(source),"executed":0,"tests":tests,"holes":analysis.holes,"selection":selection.as_ref().map(|s|&s.report)}),
        );
    }
    let mut report = if args.iter().any(|a| a == "--reuse-tests")
        && options.input.is_none()
        && options.replay.is_none()
        && options.profile.is_none()
        && !options.trace
        && analysis.holes.is_empty()
        && !program.tests.is_empty()
    {
        cache::tests(source, program, analysis, &options, engine)?
    } else {
        execute_tests(source, program, analysis, &options, engine)?
    };
    if engine != "native"
        && let Some(data) = options.profile
    {
        report["reference_profile"] = json!(*data.borrow());
    }
    if !analysis.holes.is_empty() && report.get("holes").is_none() {
        report["holes"] = json!(analysis.holes);
    }
    if let Some(selection) = selection {
        report["selection"] = selection.report;
    }
    Ok(report)
}
fn execute_tests(
    source: &str,
    program: &Program,
    analysis: &Analysis,
    options: &TestOptions,
    engine: &str,
) -> Result<Value> {
    match engine {
        "native" => run_tests(source, program, analysis, options),
        "reference" => eval::run_tests(source, program, options),
        "both" => {
            let mut native = run_tests(source, program, analysis, options)?;
            let reference = eval::run_tests(source, program, options)?;
            let a = native["tests"]
                .as_array()
                .ok_or("invalid native test report")?;
            let b = reference["tests"]
                .as_array()
                .ok_or("invalid reference test report")?;
            let mut mismatches = Vec::new();
            let mut uncertain = false;
            if a.len() != b.len() {
                return Err("differential test selections differ".into());
            }
            for (native, reference) in a.iter().zip(b) {
                if native["status"] == "UNKNOWN" || reference["status"] == "UNKNOWN" {
                    uncertain = true;
                    continue;
                }
                let same = native["name"] == reference["name"]
                    && native["status"] == reference["status"]
                    && native["model"] == reference["model"]
                    && [
                        "kind",
                        "offset",
                        "has_value",
                        "value",
                        "comparison",
                        "input",
                        "missing",
                    ]
                    .iter()
                    .all(|field| native["failure"][field] == reference["failure"][field]);
                if !same {
                    mismatches
                        .push(json!({"test":native["name"],"native":native,"reference":reference}));
                }
            }
            let empty = a.is_empty();
            if !mismatches.is_empty() {
                native["status"] = json!("FAILED");
            } else if uncertain && native["status"] != "FAILED" {
                native["status"] = json!("UNKNOWN");
            }
            native["engine"] = json!("both");
            native["differential"] = json!({"status":if !mismatches.is_empty(){"FAILED"}else if uncertain || empty{"UNKNOWN"}else{"TESTED"},"mismatches":mismatches,"reference":reference,"assurance":"Agreement only on executed cases; not proof of language soundness"});
            Ok(native)
        }
        _ => Err("--engine must be native, reference, or both".into()),
    }
}
fn option(args: &[String], name: &str) -> Result<Option<String>> {
    if let Some(i) = args.iter().position(|a| a == name) {
        return args
            .get(i + 1)
            .filter(|v| !v.starts_with("--"))
            .cloned()
            .map(Some)
            .ok_or_else(|| format!("{name} needs a value"));
    }
    Ok(None)
}
fn numeric<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> Result<T> {
    match option(args, name)? {
        Some(v) => v.parse().map_err(|_| format!("invalid {name}: {v}")),
        None => Ok(default),
    }
}
fn test_options(args: &[String]) -> Result<TestOptions> {
    let options = TestOptions {
        cases: numeric(args, "--cases", 100)?,
        seed: numeric(args, "--seed", 1)?,
        timeout_ms: numeric(args, "--timeout-ms", 2000)?,
        replay: option(args, "--value")?
            .map(|v| v.parse().map_err(|_| "invalid --value".to_string()))
            .transpose()?,
        explicit_cases: args.iter().any(|a| a == "--cases"),
        input: option(args, "--input")?
            .map(|s| serde_json::from_str(&s).map_err(|e| format!("invalid --input JSON: {e}")))
            .transpose()?,
        profile: args
            .iter()
            .any(|a| a == "--profile")
            .then(eval::Counter::default),
        incremental: args.iter().any(|a| a == "--incremental"),
        trace: args.iter().any(|arg| arg == "--trace"),
        shrink: !args.iter().any(|a| a == "--no-shrink"),
        memory_mib: numeric(args, "--memory-mib", 256)?,
        budget_ms: numeric(args, "--budget-ms", 30_000)?,
    };
    if options.cases == 0
        || options.cases > 1_000_000
        || options.timeout_ms == 0
        || options.timeout_ms > 60_000
        || options.budget_ms == 0
        || options.budget_ms > 300_000
        || options.memory_mib > 8192
    {
        return Err("cases must be 1..1000000; timeout-ms must be 1..60000".into());
    }
    Ok(options)
}
fn inspect(source: &str, program: &Program, analysis: &Analysis, args: &[String]) -> Result<Value> {
    let selected = option(args, "--symbol")?;
    let limit = numeric(args, "--max-chars", 12_000_usize)?;
    let mut remaining = limit;
    let mut incomplete = false;
    let mut functions = Vec::new();
    // Preserve BTreeMap caller order without a graph scan per declaration.
    let declarations = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect::<BTreeMap<_, _>>();
    let mut reverse = BTreeMap::<&str, Vec<&str>>::new();
    for (from, edges) in &analysis.calls {
        for to in edges {
            if selected.as_ref().is_none_or(|s| s == to) {
                reverse.entry(to).or_default().push(from);
            }
        }
    }
    for f in &program.functions {
        if selected.as_ref().is_some_and(|s| s != &f.name) {
            continue;
        }
        let full = &source[f.start..f.end];
        let snippet: String = full.chars().take(remaining).collect();
        remaining = remaining.saturating_sub(snippet.chars().count());
        incomplete |= snippet.len() < full.len();
        let dependencies=analysis.calls.get(&f.name).into_iter().flatten().map(|name| {
            if let Some(target)=declarations.get(name.as_str()) { json!({"name":name,"interface":source[target.start..target.body_start].trim(),"effects":target.effects}) }
            else if let Some(b)=check::builtin(name) { json!({"name":name,"parameters":b.params,"result":b.result,"effects":b.effects,"trusted_host_adapter":true}) }
            else { json!({"name":name}) }
        }).collect::<Vec<_>>();
        let callers = reverse
            .get(f.name.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default();
        functions.push(json!({"target":format!("fn:{}",f.name),"name":f.name,"public":f.public,"generics":f.generics,"parameters":f.params,"result":f.result,"effects":f.effects,"source":snippet,"dependencies":dependencies,"callers":callers,"contracts":{"requires":f.requires.len(),"ensures":f.ensures.len(),"assurance":"ENFORCED when executed"}}));
        if f.bounds.iter().any(Option::is_some) {
            functions.last_mut().unwrap()["bounds"] = json!(
                f.bounds
                    .iter()
                    .map(|id| id.map(|i| &program.types[i].name))
                    .collect::<Vec<_>>()
            );
        }
    }
    if functions.is_empty() && selected.is_some() {
        return Err("symbol not found".into());
    }
    let mut report = json!({"revision":revision(source),"functions":functions,"types":program.types,"holes":analysis.holes,"tests":program.tests.iter().map(|t|&t.name).collect::<Vec<_>>(),"incomplete":incomplete,"source_character_budget":limit,"resource_behavior":{"allocation":"Text operations, list construction/growth/cloning, and owned error values may allocate; transitive costs and bounds are not analyzed","deep_copies":"only explicit library operations","external_behavior":"HTTP adapter is trusted native code"}});
    if let Some(name) = selected {
        report["affected_tests"] = json!(impact::affected(analysis, &BTreeSet::from([name])));
    }
    Ok(report)
}
fn edit(path: &Path, source: &str, program: &Program, args: &[String]) -> Result<Value> {
    edit_context(path, source, program, args, None)
}
fn edit_context(
    path: &Path,
    source: &str,
    program: &Program,
    args: &[String],
    context: Option<&project::Project>,
) -> Result<Value> {
    let request_path = option(args, "--request")?.ok_or("edit requires --request path.json")?;
    let request: Value =
        serde_json::from_str(&files::read(Path::new(&request_path), files::SOURCE_LIMIT)?)
            .map_err(|e| e.to_string())?;
    if request["base_revision"] != revision(source) {
        return Ok(
            json!({"status":"FAILED","revision":revision(source),"message":"stale_revision: inspect the current source and resubmit; no changes applied"}),
        );
    }
    let edits = if let Some(edits) = request.get("edits") {
        if request.get("operation").is_some()
            || request.get("source").is_some()
            || request.get("target").is_some()
        {
            return Err("use either a single edit or an edits array".into());
        }
        edits.as_array().ok_or("edits must be an array")?.clone()
    } else {
        vec![request.clone()]
    };
    if edits.is_empty() || edits.len() > 128 {
        return Err("transaction needs 1..128 body edits".into());
    }
    let mut replacements = Vec::new();
    let mut targets = BTreeSet::new();
    let mut target_file: Option<PathBuf> = None;
    let mut file_base = 0;
    for instruction in &edits {
        if instruction["operation"] != "replace_body" {
            return Err("edits support replace_body only; interfaces, contracts, and acceptance tests are protected".into());
        }
        let target = instruction["target"]
            .as_str()
            .and_then(|s| s.strip_prefix("fn:"))
            .ok_or("target must be fn:<name>")?;
        let function = program
            .functions
            .iter()
            .find(|f| f.name == target)
            .ok_or("edit target not found")?;
        if !targets.insert(target.to_string()) {
            return Err("transaction cannot edit a function twice".into());
        }
        let owner = context.and_then(|c| c.at(function.body_start));
        if let Some(owner) = owner {
            if owner.dependency {
                return Err(
                    "package_protected: edit vendored sources explicitly and refresh keel.lock"
                        .into(),
                );
            }
            if owner.protected {
                return Err("acceptance_protected: declarations in manifest test files cannot be structurally edited".into());
            }
            if function.end > owner.end {
                return Err("declaration crosses a physical source file boundary".into());
            }
        }
        let owner_path = owner
            .map(|p| p.path.clone())
            .unwrap_or_else(|| path.to_owned());
        if target_file.as_ref().is_some_and(|p| p != &owner_path) {
            return Err(
                "atomic transactions currently require targets in one physical source file".into(),
            );
        }
        target_file = Some(owner_path);
        file_base = owner.map(|p| p.start).unwrap_or(0);
        let body = instruction["source"]
            .as_str()
            .ok_or("source must contain a replacement braced body")?;
        if !body.trim_start().starts_with('{') {
            return Err(
            "replacement must start with '{'; changing the interface or contracts is not allowed"
                .into(),
        );
        }
        // Parse in isolation first: reject attempts to escape the body and inject declarations.
        let wrapper = format!("{}{body}", &source[function.start..function.body_start]);
        let parsed = syntax::parse_with_types(&wrapper, program.types.clone())
            .map_err(|d| format!("invalid replacement body: {}", d.message))?;
        if parsed.functions.len() != 1
            || !parsed.tests.is_empty()
            || parsed.functions[0].end != wrapper.trim_end().len()
        {
            return Err("replacement must be exactly one braced body; appended declarations/comments are not accepted".into());
        }
        replacements.push((function.body_start, function.end, body.to_string()));
    }
    let run = request
        .get("run")
        .and_then(Value::as_str)
        .unwrap_or("check");
    if run != "check" && run != "affected_checks_and_tests" {
        return Err("run must be check or affected_checks_and_tests".into());
    }
    let target_file = target_file.unwrap();
    if fs::symlink_metadata(&target_file).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("structural edits require a regular source path, not a symbolic link".into());
    }
    let _lock = files::EditLock::acquire(&target_file)?;
    replacements.sort_by_key(|r| std::cmp::Reverse(r.0));
    let mut candidate = source.to_string();
    for (start, end, body) in &replacements {
        candidate.replace_range(*start..*end, body);
    }
    let (new_program, analysis) = match checked(&candidate) {
        Ok(v) => v,
        Err(v) => return Ok(json!({"status":"FAILED","applied":false,"candidate":v})),
    };
    if let Some(project) = context {
        project.policy.validate(&analysis)?;
    }
    let evidence = if run == "affected_checks_and_tests" {
        let mut options = test_options(args)?;
        options.replay = None;
        let evidence = run_tests(&candidate, &new_program, &analysis, &options)?;
        if evidence["status"] != "TESTED" {
            return Ok(json!({"status":"FAILED","applied":false,"candidate":evidence}));
        }
        Some(evidence)
    } else {
        None
    };
    let original = if let Some(context) = context {
        project::Project::load(context.manifest.as_deref().unwrap_or(path))?.source
    } else {
        files::read(path, files::SOURCE_LIMIT)?
    };
    if original != source {
        return Err("source changed during validation; edit not applied".into());
    }
    let mut new_file = if let Some(part) = context.and_then(|c| c.at(file_base)) {
        part.source.clone()
    } else {
        source.to_string()
    };
    for (start, end, body) in &replacements {
        new_file.replace_range(start - file_base..end - file_base, body);
    }
    files::atomic_write(
        &target_file,
        new_file.as_bytes(),
        Some(
            fs::metadata(&target_file)
                .map_err(|e| e.to_string())?
                .permissions(),
        ),
    )?;
    Ok(
        json!({"status":"APPLIED","base_revision":revision(source),"revision":revision(&candidate),"target":request["target"],"targets":targets,"file":target_file,"evidence":evidence,"message":"Function bodies replaced atomically; interfaces, contracts, and test source preserved."}),
    )
}
fn review(source: &str, program: &Program, args: &[String]) -> Result<Value> {
    let baseline = option(args, "--against")?.ok_or("review requires --against baseline.keel")?;
    let old_source = project::Project::load(Path::new(&baseline))?.source;
    let old = syntax::parse(&old_source).map_err(|d| d.message)?;
    let old_functions: BTreeMap<_, _> = old.functions.iter().map(|f| (&f.name, f)).collect();
    let mut changes = Vec::new();
    for f in &program.functions {
        if let Some(previous) = old_functions.get(&f.name) {
            let interface_changed =
                old_source[previous.start..previous.body_start] != source[f.start..f.body_start];
            let body_changed =
                old_source[previous.body_start..previous.end] != source[f.body_start..f.end];
            if interface_changed || body_changed {
                changes.push(json!({"function":f.name,"interface_or_contract_changed":interface_changed,"body_changed":body_changed,"effects_before":previous.effects,"effects_after":f.effects,"source_offset":f.start}));
            }
        } else {
            changes.push(json!({"function":f.name,"added":true}));
        }
    }
    for f in &old.functions {
        if !program.functions.iter().any(|n| n.name == f.name) {
            changes.push(json!({"function":f.name,"removed":true}));
        }
    }
    fn test_sources<'a>(source: &'a str, p: &'a Program) -> BTreeMap<&'a str, &'a str> {
        let starts: BTreeSet<_> = p
            .functions
            .iter()
            .map(|f| f.start)
            .chain(p.tests.iter().map(|t| t.at))
            .collect();
        p.tests
            .iter()
            .map(|t| {
                let end = starts
                    .range(t.at + 1..)
                    .next()
                    .copied()
                    .unwrap_or(source.len());
                (t.name.as_str(), source[t.at..end].trim())
            })
            .collect()
    }
    let before = test_sources(&old_source, &old);
    let after = test_sources(source, program);
    let names: BTreeSet<_> = before.keys().chain(after.keys()).copied().collect();
    let test_changes:Vec<_>=names.into_iter().filter(|name|before.get(name)!=after.get(name)).map(|name|json!({"test":name,"added":!before.contains_key(name),"removed":!after.contains_key(name),"acceptance_review_required":true})).collect();
    Ok(
        json!({"revision":revision(source),"base_revision":revision(&old_source),"changes":changes,"types_changed":old.types!=program.types,"test_changes":test_changes,"test_declarations_before":old.tests.len(),"test_declarations_after":program.tests.len(),"assurance":"UNKNOWN: review does not run tests or prove behavior","limitations":["test comparisons are textual, not semantic","resource estimates and transitive impact are not computed"]}),
    )
}
fn usage() {
    terminal::document(
        "Keel — experimental native language\n\nProject paths default to the current directory. Use keel help COMMAND for examples.\nColor: KEEL_COLOR=auto|always|never or NO_COLOR=1. Animation: KEEL_PROGRESS=off.\n\nGetting started:\n  keel [+MAJOR.MINOR.PATCH] COMMAND (local KEEL_TOOLCHAINS)\n  keel init DIRECTORY [--json]\n  keel bench PROJECT [--samples N] [--max-median-us N] [--json]\n  keel verify PROJECT [--workspace] [--summary] [--json]\n  keel lock PROJECT [--json]\n  keel pkg list|info|why|search|add|remove|update|fetch [--project DIR] [--dry-run]\n  keel doctor [--json]\n  keel --version\n\nDevelopment (FILE_OR_PROJECT is a .keel file, project directory, or keel.json):\n  keel check FILE_OR_PROJECT [--profile] [--json]\n  keel fmt FILE_OR_PROJECT [--check] [--json]\n  keel lint FILE_OR_PROJECT [--deny-warnings] [--json]\n  keel build FILE_OR_PROJECT [--profile] [--target native|wasm] [-o BINARY] [--emit-c FILE] [--incremental] [--json]\n  keel run FILE_OR_PROJECT [--profile] [--policy POLICY.json | --allow-net=127.0.0.1:PORT --allow-stdout]\n  keel test FILE_OR_PROJECT [--list | --summary] [--profile] [--engine native|reference|both]\n                 [--cases N] [--seed N] [--filter TEXT | --affected-by FUNCTION | --since BASELINE] [--value N | --input JSON] [--trace] [--incremental] [--reuse-tests]\n                 [--timeout-ms N] [--budget-ms N] [--memory-mib N] [--no-shrink] [--json]\n\nAgent tooling and offline documentation:\n  keel agent search QUERY [--json]\n  keel agent context [FILE_OR_PROJECT] [--compact] [--symbol NAME] [--max-chars N] [--json]\n  keel agent spec language|collections|stdlib|protocol|packages [--json]\n  keel agent commands [--json]\n  keel api BUILTIN [--json]\n  keel inspect FILE_OR_PROJECT [--symbol NAME] [--max-chars N] [--json]\n  keel edit FILE_OR_PROJECT --request EDIT.json [--json]\n  keel review FILE_OR_PROJECT --against BASELINE [--json]\n  keel explain FILE_OR_PROJECT --offset N [--json]\n  keel serve [--max-cache-mib N]\n\nBuilds reject holes. Tests reaching holes are BLOCKED. No network authority is granted by an effects declaration.",
    );
}
// Terminal output can include a heading even when color is disabled.
fn version_matches(output: &[u8], version: &str) -> bool {
    std::str::from_utf8(output)
        .ok()
        .and_then(|s| s.trim_end().lines().last())
        .is_some_and(|line| line.trim() == format!("keel {version}"))
}

// Only an explicit CLI selector can switch compilers. Project files can
// require a version, but cannot choose a program to execute.
fn select_toolchain(args: &mut Vec<String>) -> Result<Option<i32>> {
    let Some(version) = args.first().and_then(|s| s.strip_prefix('+')) else {
        return Ok(None);
    };
    if version.split('.').count() != 3
        || !version
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        || args.get(1).is_some_and(|s| s.starts_with('+'))
    {
        return Err("use a single +MAJOR.MINOR.PATCH selector before the command".into());
    }
    if version == env!("CARGO_PKG_VERSION") {
        args.remove(0);
        return Ok(None);
    }
    let root = env::var_os("KEEL_TOOLCHAINS")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("set KEEL_TOOLCHAINS to an absolute directory of trusted local compilers")?;
    let exe = root.join(version).join("bin/keel");
    let probe = Command::new(&exe)
        .env("KEEL_COLOR", "never")
        .arg("--version")
        .output()
        .map_err(|e| format!("local Keel {version} unavailable: {e}"))?;
    if !probe.status.success() || !version_matches(&probe.stdout, version) {
        return Err(format!("toolchain_mismatch: expected local Keel {version}"));
    }
    let status = Command::new(exe)
        .args(&args[1..])
        .status()
        .map_err(|e| e.to_string())?;
    Ok(Some(status.code().unwrap_or(1)))
}
fn execute() -> Result<i32> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if let Some(code) = select_toolchain(&mut args)? {
        return Ok(code);
    }
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") || args[0] == "help"
    {
        let topic = if args.first().is_some_and(|arg| arg == "help") {
            args.get(1)
        } else {
            args.first().filter(|arg| !arg.starts_with('-'))
        };
        if let Some(topic) = topic {
            terminal::document(
                cli::help(topic)
                    .ok_or_else(|| format!("unknown command '{topic}'; use keel --help"))?,
            );
        } else {
            usage();
        }
        return Ok(0);
    }
    if args[0] == "--version" {
        terminal::document(&format!("keel {}", env!("CARGO_PKG_VERSION")));
        return Ok(0);
    }
    if args[0] == "pkg" {
        let result = packages::execute(&args[1..])?;
        println!("{}", serde_json::to_string_pretty(&result).unwrap());
        return Ok(0);
    }
    if args[0] == "agent" {
        let mut progress =
            terminal::Progress::new(args.iter().any(|a| a == "--json"), "Reading agent context");
        let result = agent::execute(&args)?;
        progress.finish();
        let json_output = args.iter().any(|a| a == "--json");
        if json_output
            && (args.iter().any(|a| a == "--compact") || args.get(1).is_some_and(|s| s == "search"))
        {
            println!("{result}");
        } else if !json_output && let Some(content) = result.get("content").and_then(Value::as_str)
        {
            terminal::reference(content);
        } else {
            report(&result, json_output);
        }
        return Ok(if result["status"] == "FAILED" { 1 } else { 0 });
    }
    if args[0] == "serve" {
        if args.len() != 1 && !(args.len() == 3 && args[1] == "--max-cache-mib") {
            return Err("usage: keel serve [--max-cache-mib N]".into());
        }
        service::serve(numeric(&args, "--max-cache-mib", 64_usize)?)?;
        return Ok(0);
    }
    if args[0] == "doctor" {
        if args.iter().skip(1).any(|a| a != "--json") {
            return Err("usage: keel doctor [--json]".into());
        }
        let mut progress = terminal::Progress::new(
            args.iter().any(|a| a == "--json"),
            "Probing native toolchain",
        );
        let temporary = Temp::new()?;
        let (program, analysis) = checked("fn main() {}").map_err(|v| v.to_string())?;
        let outcome = compile(&program, &analysis, false, &temporary.0.join("probe"), None);
        let value = json!({"status":if outcome.is_ok(){"READY"}else{"FAILED"},"native_compiler":env::var("CC").unwrap_or_else(|_|"cc".into()),"native_probe":outcome.err(),"os":env::consts::OS,"architecture":env::consts::ARCH,"worker_memory_limits":if cfg!(target_os="linux"){"RLIMIT_AS"}else{"not enforced on this platform"},"production_readiness":"NOT CERTIFIED; see docs/design-status.json"});
        progress.finish();
        report(&value, args.iter().any(|a| a == "--json"));
        return Ok(if value["status"] == "READY" { 0 } else { 1 });
    }
    if args[0] == "api" {
        if !(args.len() == 2 || (args.len() == 3 && args[2] == "--json")) {
            return Err("usage: keel api BUILTIN [--json]".into());
        }
        let name = &args[1];
        if matches!(name.as_str(), "list.map" | "list.filter" | "list.fold") {
            let mut params = json!([["ListInt", "Read"]]);
            let (closure, result) = match name.as_str() {
                "list.fold" => {
                    params.as_array_mut().unwrap().push(json!(["Int", "Value"]));
                    ("|acc, item| Int", "Int")
                }
                "list.map" => ("|item| Int", "ListInt"),
                _ => ("|item| Bool", "ListInt"),
            };
            params
                .as_array_mut()
                .unwrap()
                .push(json!([closure, "Closure"]));
            report(
                &json!({"name":name,"parameters":params,"result":result,"effects":[],"captures":"read only","trusted_host_adapter":false}),
                args.iter().any(|s| s == "--json"),
            );
            return Ok(0);
        }
        if name == "test.reach" {
            report(
                &json!({"name":name,"parameters":[["declared Text literal","Read"]],"result":"Unit","test_only":true,"requires":"model with reaches targets","trusted_host_adapter":false}),
                args.iter().any(|a| a == "--json"),
            );
            return Ok(0);
        }
        if name == "parallel.map"
            || name == "http.serve"
            || name == "http.serve_app"
            || name == "http.serve_api"
        {
            let value = if name == "parallel.map" {
                json!({"name":name,"parameters":[["ListInt","Read"],["named pure fn(Int) -> Int","Function"]],"result":"ListInt","effects":[],"trusted_host_adapter":true,"max_workers":4})
            } else if name == "http.serve_api" {
                json!({"name":name,"parameters":[["Int","Value"],["Text","Read"],["named fn(read Text, read Text, read Text, read Text) -> Text","Function"]],"result":"Unit","effects":["net.listen","fs.read","handler effects"],"trusted_host_adapter":true,"static_fallback":"GET/HEAD after handler returns 404; empty root disables files","request":"method, raw target including query, CRLF headers, UTF-8 body"})
            } else if name == "http.serve_app" {
                json!({"name":name,"parameters":[["Int","Value"],["Text","Read"],["named fn(read Text, read Text, read Text) -> Text","Function"]],"result":"Unit","effects":["net.listen","fs.read","handler effects"],"trusted_host_adapter":true,"static_fallback":"GET/HEAD after handler returns 404; empty root disables files","request":"method, path without query, UTF-8 body"})
            } else {
                json!({"name":name,"parameters":[["Int","Value"],["named pure fn(read Text) -> Text","Function"]],"result":"Unit","effects":["net.listen"],"trusted_host_adapter":true})
            };
            report(&value, args.iter().any(|a| a == "--json"));
            return Ok(0);
        }
        let signature = check::builtin(name)
            .ok_or("unknown builtin; use keel agent spec stdlib or keel agent spec language")?;
        let mut api = json!({"name":name,"parameters":signature.params,"result":signature.result,"effects":signature.effects,"trusted_host_adapter":true});
        if name == "task.scope" || name == "task.publish" {
            api["parameters"][1] = json!([
                "pure fn(Int, Int) -> enum { Yield(Int), Done(Int), Cancel(Text) }",
                "Worker"
            ]);
            api["arguments"] = json!(["input", "worker", "width", "steps", "seed", "output"]);
            api["max_workers"] = json!(4);
        }
        if name.starts_with("test.") {
            api["test_only"] = json!(true);
            let fixture = signature.effects[0].trim_start_matches("test.");
            api["requires"] = json!(format!("test or property with {fixture}"));
            api["trusted_host_adapter"] = json!(false);
        }
        if name == "test.advance_clock" {
            api["requires"] =
                json!("test or property with clock(START_MS); nonnegative delta in milliseconds");
        }
        report(&api, args.iter().any(|a| a == "--json"));
        return Ok(0);
    }
    cli::default_project(&mut args);
    cli::validate(&args)?;
    let command = &args[0];
    let path = PathBuf::from(args.get(1).ok_or("expected source file")?);
    let json_output = args.iter().any(|a| a == "--json");
    let mut progress = terminal::Progress::new(json_output, "Loading project");
    if command == "verify" && args.iter().any(|s| s == "--workspace") {
        let value = verify::workspace(&path, &args)?;
        progress.finish();
        println!("{value}");
        return Ok(if value["status"] == "TESTED" { 0 } else { 1 });
    }
    if command == "lock" {
        let value = project::Project::lock(&path)?;
        progress.finish();
        report(&value, json_output);
        return Ok(0);
    }
    if command == "init" {
        progress.stage("Initializing project");
        let value = project::init(&path)?;
        progress.finish();
        report(&value, json_output);
        return Ok(0);
    }
    let profile = args.iter().any(|a| a == "--profile");
    let start = Instant::now();
    let project = project::Project::load(&path)?;
    let loaded = Instant::now();
    let source = &project.source;
    progress.stage("Checking types and ownership");
    let (program, analysis) = match checked(source) {
        Ok(v) => v,
        Err(mut v) => {
            project.annotate(&mut v);
            progress.finish();
            terminal::report(&v, json_output, Some(&project));
            return Ok(1);
        }
    };
    let checked_at = Instant::now();
    progress.stage(match command.as_str() {
        "lint" => "Linting bindings and effects",
        "fmt" => "Formatting source",
        "build" | "run" => "Building native executable",
        "test" | "verify" => "Checking tests",
        "edit" => "Validating structural edits",
        "review" => "Reviewing source changes",
        "inspect" => "Inspecting project symbols",
        "explain" => "Reading source context",
        _ => "Checking types and ownership",
    });
    let mut value = match command.as_str() {
        "check" => {
            json!({"status":if analysis.holes.is_empty(){"CHECKED"}else{"INCOMPLETE"},"revision":revision(source),"functions":program.functions.len(),"tests":program.tests.len(),"holes":analysis.holes,"message":"Parsing, types, ownership, and declared effects checked. No behavioral proof or tests implied."})
        }
        "inspect" => inspect(source, &program, &analysis, &args)?,
        "lint" => lint::run(
            source,
            &program,
            args.iter().any(|a| a == "--deny-warnings"),
        ),
        "fmt" => {
            let mut changed = Vec::new();
            let mut types = Vec::new();
            for part in &project.parts {
                if part.dependency {
                    continue;
                }
                let formatted = format::source(&part.source);
                types = syntax::parse_with_types(&formatted, types)
                    .map_err(|d| format!("formatter produced invalid syntax: {}", d.message))?
                    .types;
                if formatted != part.source {
                    changed.push((part, formatted));
                }
            }
            let check_only = args.iter().any(|a| a == "--check");
            if !check_only {
                for (part, formatted) in &changed {
                    let _lock = files::EditLock::acquire(&part.path)?;
                    if files::read(&part.path, files::SOURCE_LIMIT)? != part.source {
                        return Err("source changed while formatting".into());
                    }
                    files::atomic_write(
                        &part.path,
                        formatted.as_bytes(),
                        Some(
                            fs::metadata(&part.path)
                                .map_err(|e| e.to_string())?
                                .permissions(),
                        ),
                    )?;
                }
            }
            json!({"status":if check_only && !changed.is_empty(){"FAILED"}else{"FORMATTED"},"changed":changed.iter().map(|(p,_)|&p.path).collect::<Vec<_>>(),"check_only":check_only,"message":"Conservative indentation/whitespace formatting; string bytes and comments preserved."})
        }
        "build" if option(&args, "--target")?.as_deref() == Some("wasm") => {
            if !analysis.holes.is_empty() {
                return Err("Wasm builds reject unresolved holes".into());
            }
            if args.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "--pgo" | "--emit-c" | "--incremental" | "--profile"
                )
            }) {
                return Err(
                    "Wasm does not support --pgo, --emit-c, --profile or --incremental".into(),
                );
            }
            let output = PathBuf::from(
                option(&args, "-o")?.unwrap_or_else(|| format!("build/{}.wasm", project.name)),
            );
            files::protect(&output, &project.inputs)?;
            let (bytes, exports) = wasm::emit(&program, &analysis)?;
            files::atomic_write(&output, &bytes, None)?;
            json!({"status":"BUILT","backend":"WebAssembly","binary":output,"bytes":bytes.len(),"exports":exports,"revision":revision(source),"contracts":"ENFORCED"})
        }
        "build" | "run" => {
            if option(&args, "--target")?.is_some_and(|v| v != "native") {
                return Err("--target must be native or wasm".into());
            }
            if !analysis.holes.is_empty() {
                progress.finish();
                report(
                    &json!({"status":"FAILED","holes":analysis.holes,"message":"Release builds reject unresolved holes."}),
                    json_output,
                );
                return Ok(1);
            }
            if !program.functions.iter().any(|f| f.name == "main") {
                return Err("executable requires fn main()".into());
            }
            let output = PathBuf::from(
                option(&args, "-o")?.unwrap_or_else(|| format!("build/{}", project.name)),
            );
            let policy = option(&args, "--policy")?;
            let permissions = if let Some(policy) = &policy {
                project::policy(Path::new(policy))?
            } else {
                args.iter()
                    .filter(|a| a.starts_with("--allow-"))
                    .cloned()
                    .collect()
            };
            let mut protected_inputs = project.inputs.clone();
            if let Some(policy) = policy {
                protected_inputs.push(PathBuf::from(policy));
            }
            files::protect(&output, &protected_inputs)?;
            let emit_c = option(&args, "--emit-c")?;
            if let Some(c) = &emit_c {
                files::protect(Path::new(c), &protected_inputs)?;
                if files::aliases(&output, Path::new(c))
                    || files::normalized(&output)? == files::normalized(Path::new(c))?
                {
                    return Err("binary and emitted C outputs must be distinct".into());
                }
            }
            let pgo = args.iter().any(|a| a == "--pgo");
            let incremental = if pgo {
                if profile
                    || args.iter().any(|a| a == "--incremental")
                    || program
                        .functions
                        .iter()
                        .any(|f| f.name == "main" && !f.effects.is_empty())
                {
                    return Err(
                        "--pgo requires a pure main without --profile or --incremental".into(),
                    );
                }
                compile_source(
                    &native::emit(&program, &analysis, false),
                    &analysis,
                    false,
                    &output,
                    emit_c.as_deref(),
                    Some(5000),
                )?;
                None
            } else if args.iter().any(|a| a == "--incremental") {
                Some(cache::compile(
                    &program,
                    &analysis,
                    false,
                    &output,
                    emit_c.as_deref(),
                    profile,
                )?)
            } else {
                compile_mode(
                    &program,
                    &analysis,
                    false,
                    &output,
                    emit_c.as_deref(),
                    profile,
                )?;
                None
            };
            if command == "run" {
                progress.finish();
                let mut child = Command::new(fs::canonicalize(&output).map_err(|e| e.to_string())?);
                child.args(permissions);
                let status = process::retry_executable_busy(
                    || child.spawn(),
                    Instant::now() + Duration::from_millis(250),
                )
                .and_then(|mut process| process.wait())
                .map_err(|e| e.to_string())?;
                return Ok(status.code().unwrap_or(1));
            }
            let mut result = json!({"status":"BUILT","revision":revision(source),"binary":output,"backend":"C11 → system native compiler","contracts":"ENFORCED"});
            result["pgo"] = json!(pgo);
            result["native_flags"] = json!(native_flags()?);
            if let Some(build) = incremental {
                result["build"] = build;
            }
            result
        }
        "bench" => bench::run(source, &program, &analysis, &args)?,
        "test" => test_engine(source, &program, &analysis, &args)?,
        "verify" => verify::project(&project, &program, &analysis, &args)?,
        "edit" => {
            if project.manifest.is_none() && project.parts[0].protected {
                return Err("acceptance_protected: this file is listed in its containing project's acceptance tests or dependencies".into());
            }
            if project.manifest.is_some() {
                edit_context(&path, source, &program, &args, Some(&project))?
            } else {
                edit(&path, source, &program, &args)?
            }
        }
        "review" => review(source, &program, &args)?,
        "explain" => {
            let offset = numeric(&args, "--offset", 0_usize)?;
            if offset > source.len() || !source.is_char_boundary(offset) {
                return Err("offset must be a UTF-8 byte boundary in the source".into());
            }
            let d = Diagnostic::new(source, offset, "source_location", "");
            let lines = source
                .lines()
                .enumerate()
                .filter(|(i, _)| i.abs_diff(d.line - 1) <= 2)
                .map(|(i, line)| json!({"line":i+1,"source":line}))
                .collect::<Vec<_>>();
            json!({"revision":revision(source),"offset":offset,"line":d.line,"column":d.column,"context":lines,"function":program.functions.iter().find(|f|offset>=f.start && offset<f.end).map(|f|&f.name),"message":"Use test --filter NAME --trace for a reference execution trace."})
        }
        _ => return Err(format!("unknown command '{command}'; use keel --help")),
    };
    if profile {
        let end = Instant::now();
        value["timing_us"] = json!({"load":(loaded-start).as_micros(),"parse_and_check":(checked_at-loaded).as_micros(),"command":(end-checked_at).as_micros(),"total":(end-start).as_micros()});
    }
    let packages = project
        .parts
        .iter()
        .filter(|p| p.dependency)
        .map(|p| json!({"path":p.path,"sha256":cache::digest(p.source.as_bytes())}))
        .collect::<Vec<_>>();
    if !packages.is_empty() {
        value["packages"] = json!(packages);
    }
    let summary = args.iter().any(|a| a == "--summary");
    if summary {
        agent::summarize(&mut value);
    }
    project.annotate(&mut value);
    let failed = matches!(
        value["status"].as_str(),
        Some("FAILED" | "BLOCKED" | "UNKNOWN" | "INCOMPLETE")
    );
    progress.finish();
    if command == "bench" || summary || args.iter().any(|a| a == "--list") {
        println!("{value}");
    } else {
        terminal::report(&value, json_output, Some(&project));
    }
    Ok(if failed { 1 } else { 0 })
}
fn main() {
    match execute() {
        Ok(code) => std::process::exit(code),
        Err(message) => {
            if env::args().any(|a| a == "--json") {
                println!(
                    "{}",
                    json!({"status":"FAILED","kind":"tool_error","message":message})
                );
            } else {
                terminal::error(&message);
            }
            std::process::exit(2);
        }
    }
}
