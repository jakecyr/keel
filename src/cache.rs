//! Opt-in local reuse. An object is identified by its generated code and
//! toolchain. A test result uses the checked dependency graph, independently
//! of how those declarations were partitioned for native compilation.
use crate::{
    Analysis, Program, Result, Temp, TestOptions, build_timeout, execute_tests, files, impact,
    native, native_libraries, publish, revision, run_compiler,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::{Duration, Instant},
};

// The byte-array type in sha2 0.11 no longer implements LowerHex.
// Preserve the two lowercase digits per byte used by locks and cache keys.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(output, "{byte:02x}").unwrap();
    }
    output
}

pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
fn error(e: std::io::Error) -> String {
    e.to_string()
}
fn identity() -> Result<&'static str> {
    static ID: OnceLock<Result<String>> = OnceLock::new();
    ID.get_or_init(|| {
        let exe = env::current_exe().map_err(error)?;
        Ok(digest(&fs::read(exe).map_err(error)?))
    })
    .as_deref()
    .map_err(Clone::clone)
}

struct Store(PathBuf);
impl Store {
    fn open() -> Result<Self> {
        let base = env::var_os("KEEL_CACHE_DIR")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/keel")))
            .ok_or("set KEEL_CACHE_DIR or HOME to use local caching")?;
        if !base.is_absolute() {
            return Err("cache path must be absolute".into());
        }
        let dir = base.join("v1");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&dir).map_err(error)?;
        let meta = dir.symlink_metadata().map_err(error)?;
        if !meta.is_dir() {
            return Err("cache requires a private directory".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: geteuid takes no arguments and has no preconditions.
            if meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
                return Err(
                    "cache directory must be owned by the current user and private (0700)".into(),
                );
            }
        }
        Ok(Self(dir))
    }
    // Detect corrupt, swapped and partial entries. The local user's cache,
    // like their compiler toolchain, is trusted. This is not authentication.
    fn read(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.0.join(key);
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
            return None;
        }
        let data = fs::read(path).ok()?;
        let (hash, body) = data.split_at_checked(32)?;
        let computed = Sha256::new()
            .chain_update(key)
            .chain_update(body)
            .finalize();
        (hash == &computed[..]).then(|| body.to_vec())
    }
    fn write(&self, key: &str, body: &[u8]) -> Result<()> {
        let mut data = Sha256::new()
            .chain_update(key)
            .chain_update(body)
            .finalize()
            .to_vec();
        data.extend_from_slice(body);
        files::atomic_write(&self.0.join(key), &data, None)
    }
}
fn compiler() -> Command {
    Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()))
}
fn toolchain() -> Result<String> {
    let cmd = compiler();
    let name = cmd.get_program();
    let path = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .ok_or("native compiler unavailable")?;
    let path = path.canonicalize().map_err(error)?;
    let meta = path.metadata().map_err(error)?;
    let vars = [
        "CC",
        "KEEL_NATIVE_PROFILE",
        "SDKROOT",
        "DEVELOPER_DIR",
        "MACOSX_DEPLOYMENT_TARGET",
        "CPATH",
        "C_INCLUDE_PATH",
        "LIBRARY_PATH",
        "PKG_CONFIG_PATH",
        "PATH",
        "LD_LIBRARY_PATH",
        "DYLD_LIBRARY_PATH",
    ];
    let env = vars.map(env::var_os);
    Ok(format!(
        "{name:?}{path:?}{}{:?}{env:?}",
        meta.len(),
        meta.modified().map_err(error)?
    ))
}

// The dependency file includes system headers. If the compiler emits an
// unfamiliar Make escape or a relative dependency, fall back to preprocessing.
#[derive(serde::Deserialize, serde::Serialize)]
struct Headers {
    fingerprint: String,
    files: BTreeMap<PathBuf, String>,
}

impl Headers {
    fn record(deps: &Path, input: &Path, expanded: String) -> Option<Self> {
        let data = fs::read_to_string(deps).ok()?.replace("\\\n", " ");
        let mut files = BTreeMap::new();
        let mut seen_input = false;
        for item in data.split_once(':')?.1.split_whitespace() {
            let file = Path::new(item);
            if file == input {
                seen_input = true;
                continue;
            }
            if !file.is_absolute() || item.contains(['\\', '$']) {
                return None;
            }
            files.insert(file.to_owned(), digest(&fs::read(file).ok()?));
        }
        (seen_input && !files.is_empty()).then_some(Self {
            fingerprint: expanded,
            files,
        })
    }

    fn validate(bytes: &[u8]) -> Option<String> {
        let entry: Self = serde_json::from_slice(bytes).ok()?;
        for (path, hash) in entry.files {
            if digest(&fs::read(path).ok()?) != hash {
                return None;
            }
        }
        Some(entry.fingerprint)
    }
}

impl Store {
    // Reuse the same inode on a warm run. Link into a private per-run
    // directory before validating, so concurrent replacement is harmless.
    fn restore_worker(&self, key: &str, output: &Path) -> bool {
        let Some(hash) = self.read(&format!("digest-{key}")) else {
            return false;
        };
        let path = self.0.join(key);
        let valid = |file: &Path| {
            let meta = file.symlink_metadata().ok()?;
            if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o7777 != 0o700 {
                    return None;
                }
            }
            let bytes = fs::read(file).ok()?;
            (digest(&bytes).as_bytes() == hash).then_some((bytes, meta.permissions()))
        };
        if fs::hard_link(&path, output).is_ok() {
            if valid(output).is_some() {
                return true;
            }
            let _ = fs::remove_file(output);
            return false;
        }
        valid(&path)
            .is_some_and(|(bytes, mode)| files::atomic_write(output, &bytes, Some(mode)).is_ok())
    }
    fn save_worker(&self, key: &str, path: &Path) -> Result<()> {
        let bytes = fs::read(path).map_err(error)?;
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::PermissionsExt;
            Some(fs::Permissions::from_mode(0o700))
        };
        #[cfg(not(unix))]
        let permissions = None;
        files::atomic_write(&self.0.join(key), &bytes, permissions)?;
        self.write(&format!("digest-{key}"), digest(&bytes).as_bytes())
    }
}

pub fn compile(
    program: &Program,
    analysis: &Analysis,
    tests: bool,
    output: &Path,
    emit_c: Option<&str>,
    profile: bool,
) -> Result<Value> {
    let start = Instant::now();
    let deadline = start + Duration::from_millis(build_timeout()?);
    let run = |command: &mut Command| -> Result<()> {
        let millis = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u64;
        if millis == 0 {
            return Err("compiler_execution_limit: incremental build ran out of time".into());
        }
        run_compiler(command, millis)
    };
    let temp = Temp::new()?;
    let store = Store::open()?;
    let units = native::modules(program, analysis, tests);
    let units = if profile {
        units.profile(program)
    } else {
        units
    };
    if let Some(path) = emit_c {
        files::atomic_write(Path::new(path), units.single().as_bytes(), None)?;
    }
    let header = temp.0.join("shared.h");
    fs::write(&header, &units.header).map_err(error)?;
    let mut libs = compiler();
    native_libraries(&mut libs, analysis, tests)?;
    let flags = libs.get_args().collect::<Vec<_>>();
    let opts = crate::native_flags()?;
    let common = |command: &mut Command| {
        command.args(opts).args(&flags);
    };
    let context = Sha256::new()
        .chain_update("keel-objects-v2")
        .chain_update(identity()?)
        .chain_update(toolchain()?)
        .chain_update(format!("{flags:?}{opts:?}"))
        .chain_update(units.header.as_bytes());
    let standalone = tests && !native::uses_builtin(analysis, "xml.text");
    let header_key = (standalone
        && ["CPATH", "C_INCLUDE_PATH", "SDKROOT", "DEVELOPER_DIR"]
            .iter()
            .all(|k| env::var_os(k).is_none()))
    .then(|| format!("includes-{}", hex(&context.clone().finalize())));
    // For a small selection, compiling and linking one translation unit is
    // cheaper than starting the compiler separately for each declaration.
    // Collect system dependencies in the same invocation on a miss.
    if header_key.is_some() && units.functions.len() <= 8 {
        let source = units.single();
        let key = format!(
            "worker-{}",
            hex(&context
                .clone()
                .chain_update("single")
                .chain_update(&source)
                .finalize())
        );
        let deps_key = format!("deps-{key}");
        let hit = store
            .read(&deps_key)
            .and_then(|data| Headers::validate(&data))
            .is_some_and(|id| id == key && store.restore_worker(&key, output));
        if !hit {
            let path = temp.0.join("worker.c");
            let deps = temp.0.join("worker.d");
            let binary = temp.0.join("program");
            fs::write(&path, source).map_err(error)?;
            let mut cc = compiler();
            common(&mut cc);
            cc.args(["-MD", "-MF"])
                .arg(&deps)
                .arg(&path)
                .arg("-o")
                .arg(&binary);
            run(&mut cc)?;
            if let Some(record) = Headers::record(&deps, &path, key.clone()) {
                store.save_worker(&key, &binary)?;
                store.write(&deps_key, &serde_json::to_vec(&record).unwrap())?;
            }
            publish(&binary, output)?;
        }
        return Ok(
            json!({"incremental":true,"reused_headers":hit,"reused_test_worker":hit,"reused_objects":0,"compiled_objects":usize::from(!hit),"declarations_per_object":units.functions.len(),"elapsed_us":start.elapsed().as_micros(),"single_unit":true}),
        );
    }
    let cached = header_key
        .as_deref()
        .and_then(|key| store.read(key))
        .and_then(|data| Headers::validate(&data));
    let reused_headers = cached.is_some();
    let fingerprint = if let Some(hash) = cached {
        hash
    } else {
        let expanded = temp.0.join("shared.i");
        let deps = temp.0.join("shared.d");
        let mut preprocess = compiler();
        common(&mut preprocess);
        if header_key.is_some() {
            preprocess.args(["-MD", "-MF"]).arg(&deps);
        }
        preprocess
            .args(["-E", "-P", "-x", "c"])
            .arg(&header)
            .arg("-o")
            .arg(&expanded);
        run(&mut preprocess)?;
        let hash = digest(&fs::read(&expanded).map_err(error)?);
        if let Some(key) = &header_key
            && let Some(record) = Headers::record(&deps, &header, hash.clone())
        {
            store.write(key, &serde_json::to_vec(&record).unwrap())?;
        }
        hash
    };
    let context = context.chain_update(fingerprint);
    let target = temp.0.join("program");
    let mut link = compiler();
    let mut reused = 0;
    let mut compiled = 0;
    // Amortize the front-end cost of parsing C headers on larger projects.
    let size = if units.functions.len() <= 16 {
        1
    } else {
        units.functions.len().div_ceil(32).max(4)
    };
    let worker_key = standalone.then(|| {
        let mut key = context.clone().chain_update("keel-test-worker-v2");
        for src in units.functions.iter().chain(std::iter::once(&units.driver)) {
            key.update(src.len().to_le_bytes());
            key.update(src.as_bytes());
        }
        format!("worker-{}", hex(&key.finalize()))
    });
    let publish_start = Instant::now();
    if let Some(key) = &worker_key
        && store.restore_worker(key, output)
    {
        return Ok(
            json!({"incremental":true,"reused_headers":reused_headers,"reused_test_worker":true,"reused_objects":0,"compiled_objects":0,"declarations_per_object":size,"elapsed_us":start.elapsed().as_micros(),"link_and_publish_us":publish_start.elapsed().as_micros()}),
        );
    }
    let groups = units
        .functions
        .chunks(size)
        .map(|chunk| ("KEEL_UNIT", chunk.concat()))
        .chain(std::iter::once(("KEEL_DRIVER", units.driver)));
    for (i, (role, body)) in groups.enumerate() {
        let text = format!("#define {role} 1\n#include \"shared.h\"\n{body}");
        let key = format!(
            "object-{}",
            hex(&context.clone().chain_update(&text).finalize())
        );
        let object = temp.0.join(format!("unit{i}.o"));
        if let Some(data) = store.read(&key) {
            fs::write(&object, data).map_err(error)?;
            reused += 1;
        } else {
            let cpath = temp.0.join(format!("unit{i}.c"));
            fs::write(&cpath, text).map_err(error)?;
            let mut cmd = compiler();
            common(&mut cmd);
            cmd.arg("-c").arg(cpath).arg("-o").arg(&object);
            run(&mut cmd)?;
            store.write(&key, &fs::read(&object).map_err(error)?)?;
            compiled += 1;
        }
        link.arg(&object);
    }
    let linking = Instant::now();
    link.args(opts).args(flags).arg("-o").arg(&target);
    run(&mut link)?;
    if let Some(key) = &worker_key {
        store.save_worker(key, &target)?;
    }
    publish(&target, output)?;
    Ok(
        json!({"incremental":true,"reused_headers":reused_headers,"reused_test_worker":false,"reused_objects":reused,"compiled_objects":compiled,"declarations_per_object":size,"elapsed_us":start.elapsed().as_micros(),"link_and_publish_us":linking.elapsed().as_micros()}),
    )
}

fn closure_key(
    base: &Sha256,
    source: &str,
    test: &crate::syntax::Test,
    analysis: &Analysis,
    functions: &BTreeMap<&str, &str>,
) -> Option<String> {
    let mut stack = vec![format!("test:{}", test.name)];
    let mut seen = BTreeSet::new();
    let mut key = base.clone();
    key.update(digest(&source.as_bytes()[test.at..test.end]));
    while let Some(name) = stack.pop() {
        // These operations depend on external library versions or OS threads.
        if matches!(
            name.as_str(),
            "xml.text" | "parallel.map" | "task.scope" | "task.publish"
        ) {
            return None;
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(body) = functions.get(name.as_str()) {
            key.update(digest(body.as_bytes()));
        }
        if let Some(calls) = analysis.calls.get(&name) {
            stack.extend(calls.iter().cloned());
        }
    }
    Some(format!("pass-{}", hex(&key.finalize())))
}
fn valid(record: &Value, name: &str, both: bool) -> bool {
    let passed = |t: &Value| {
        t["status"] == "TESTED"
            && t["name"] == name
            && t["failure"].is_null()
            && t["cases"].as_u64().is_some_and(|n| n > 0)
            && (t["model"].is_null() || t["model"]["complete"] == true)
    };
    record["revision"].is_string()
        && passed(&record["test"])
        && (!both || passed(&record["reference"]))
}
pub fn tests(
    source: &str,
    program: &Program,
    analysis: &Analysis,
    options: &TestOptions,
    engine: &str,
) -> Result<Value> {
    let store = Store::open()?;
    let both = engine == "both";
    let base = Sha256::new()
        .chain_update("keel-tested-v1")
        .chain_update(identity()?)
        .chain_update(env::consts::OS)
        .chain_update(env::consts::ARCH)
        .chain_update(if engine == "reference" {
            String::new()
        } else {
            toolchain()?
        })
        .chain_update(serde_json::to_vec(&program.types).unwrap())
        .chain_update(
            json!([
                engine,
                options.incremental,
                options.seed,
                options.cases,
                options.explicit_cases,
                options.timeout_ms,
                options.memory_mib,
                options.budget_ms,
                options.shrink
            ])
            .to_string(),
        );
    let functions = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), &source[f.start..f.end]))
        .collect();
    let mut fresh = BTreeSet::new();
    let mut entries = Vec::new();
    for test in &program.tests {
        let key = closure_key(&base, source, test, analysis, &functions);
        let hit = key
            .as_ref()
            .and_then(|k| store.read(k))
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(|v| valid(v, &test.name, both));
        if hit.is_none() {
            fresh.insert(test.name.clone());
        }
        entries.push((key, hit));
    }
    let count = fresh.len();
    let subset = impact::subset(program, analysis, fresh, json!({}));
    let mut report = execute_tests(source, &subset.program, &subset.analysis, options, engine)?;
    let mut results = Vec::new();
    let mut references = Vec::new();
    let mut idx = 0;
    let mut stored = 0;
    for ((key, hit), test) in entries.into_iter().zip(&program.tests) {
        let (mut record, cached) = if let Some(record) = hit {
            (record, true)
        } else {
            let mut item = json!({"revision":report["revision"],"test":report["tests"][idx]});
            if both {
                item["reference"] = report["differential"]["reference"]["tests"][idx].clone();
            }
            if let Some(key) = key
                && valid(&item, &test.name, both)
                && (!both || report["differential"]["status"] == "TESTED")
            {
                store.write(&key, &serde_json::to_vec(&item).unwrap())?;
                stored += 1;
            }
            idx += 1;
            (item, false)
        };
        for (field, out) in [("test", &mut results), ("reference", &mut references)] {
            if field == "reference" && !both {
                continue;
            }
            let mut test = record[field].take();
            test["cached"] = json!(cached);
            if cached {
                test["tested_revision"] = record["revision"].clone();
            }
            out.push(test);
        }
    }
    // An empty selection never comes here. An all-hit invocation has no new
    // execution, and every restored result was independently checked above.
    if count == 0 && !results.is_empty() {
        report["status"] = json!("TESTED");
        if both {
            report["differential"]["status"] = json!("TESTED");
            report["differential"]["reference"]["status"] = json!("TESTED");
        }
    }
    if both {
        report["differential"]["reference"]["tests"] = json!(references);
    }
    report["cache"] = json!({"executed":count,"reused":results.len()-count,"stored":stored,"fresh_validation":count==results.len(),"revision":revision(source)});
    report["tests"] = json!(results);
    Ok(report)
}

#[test]
fn lock_encoding_preserves_zeroes_and_lowercase() {
    assert_eq!(hex(&[0, 1, 15, 16, 170, 255]), "00010f10aaff");
}

#[test]
fn dependency_records_detect_header_changes_and_fail_closed() {
    let tmp = Temp::new().unwrap();
    let input = tmp.0.join("worker.c");
    let header = tmp.0.join("included.h");
    let file = tmp.0.join("deps.d");
    if tmp.0.to_string_lossy().contains(char::is_whitespace) {
        return;
    }
    fs::write(&header, b"first").unwrap();
    fs::write(
        &file,
        format!("out: {} {}\n", header.display(), input.display()),
    )
    .unwrap();
    let record = Headers::record(&file, &input, "test".into()).unwrap();
    let bytes = serde_json::to_vec(&record).unwrap();
    assert_eq!(Headers::validate(&bytes).as_deref(), Some("test"));
    fs::write(&header, b"other").unwrap();
    assert!(Headers::validate(&bytes).is_none());
    fs::remove_file(&header).unwrap();
    assert!(Headers::validate(&bytes).is_none());
    fs::write(file, "out: incomplete").unwrap();
    assert!(Headers::validate(b"broken").is_none());
}
