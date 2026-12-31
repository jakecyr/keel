//! Package changes use the compiler's project loader. An unrelated dependency
//! changing on disk must never be approved as a side effect of another edit.
use crate::{Result, checked, files, project::Project};
use serde_json::{Value, json};
use std::{fs, path::Path};

const CATALOG: &[(&str, &str)] = &[
    ("ordered", include_str!("packages/ordered.keel")),
    ("stats", include_str!("packages/stats.keel")),
];

pub fn bundled(name: &str) -> Result<&'static str> {
    CATALOG
        .iter()
        .find(|(alias, _)| *alias == name)
        .map(|(_, src)| *src)
        .ok_or_else(|| format!("unknown bundled package {name}"))
}

fn search(root: &Path, query: &str) -> Result<Value> {
    let mut result = if root.join("keel.json").is_file() {
        describe(root, None, Some(query))?
    } else {
        json!({"schema":1,"packages":[]})
    };
    let mut catalog = Vec::new();
    for &(name, source) in CATALOG {
        let exports = source
            .lines()
            .map(str::trim)
            .filter_map(|s| s.strip_suffix(" {"))
            .filter(|s| s.starts_with("pub fn "))
            .collect::<Vec<_>>();
        if name.contains(query) || exports.iter().any(|sig| sig.contains(query)) {
            catalog.push(json!({"name":name,"sha256":crate::cache::digest(source.as_bytes()),"exports":exports,"preview":format!("keel pkg add {name} --dry-run")}));
        }
    }
    result["catalog"] = json!(catalog);
    Ok(result)
}

pub fn execute(args: &[String]) -> Result<Value> {
    let mut path = None;
    let mut dry = false;
    let mut words = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--project" if path.is_none() => {
                path = Some(
                    args.next()
                        .filter(|v| !v.starts_with('-'))
                        .ok_or("expected --project DIR")?,
                )
            }
            "--json" => (),
            "--dry-run" if !dry => dry = true,
            _ if arg.starts_with('-') => return Err(format!("unexpected package option {arg}")),
            _ => words.push(arg),
        }
    }
    let root = Path::new(path.unwrap_or("."));
    match words.as_slice() {
        ["fetch", name, remote, hash] => vendor(root, name, remote, hash, dry, download),
        ["add", name] => {
            bundled(name)?;
            change(root, "add", name, Some(&format!("keel:{name}")), dry)
        }
        ["add", name, source] => change(root, "add", name, Some(source), dry),
        [action @ ("remove" | "update"), name] => change(root, action, name, None, dry),
        ["list"] if !dry => describe(root, None, None),
        ["search"] if !dry => search(root, ""),
        ["search", query] if !dry => search(root, query),
        ["info" | "why", name] if !dry => describe(root, Some(name), None),
        _ => Err("use keel help pkg for supported package commands".into()),
    }
}

fn describe(root: &Path, name: Option<&str>, query: Option<&str>) -> Result<Value> {
    let project = Project::load(root)?;
    let manifest = project
        .manifest
        .as_ref()
        .ok_or("expected project directory")?;
    let config: Value =
        serde_json::from_str(&files::read(manifest, 65536)?).map_err(|e| e.to_string())?;
    let (program, analysis) = checked(&project.source).map_err(|v| v.to_string())?;
    let mut packages = Vec::new();
    for (alias, pin) in &project.policy.pins {
        if name.is_some_and(|n| n != alias) {
            continue;
        }
        let prefix = format!("{alias}.");
        let exports = program
            .functions
            .iter()
            .filter(|f| f.public && f.name.starts_with(&prefix))
            .map(|f| project.source[f.start..f.body_start].trim())
            .collect::<Vec<_>>();
        if query.is_some_and(|q| !alias.contains(q) && !exports.iter().any(|sig| sig.contains(q))) {
            continue;
        }
        let callers = analysis
            .calls
            .iter()
            .filter(|(caller, edges)| {
                !caller.starts_with(&prefix) && edges.iter().any(|to| to.starts_with(&prefix))
            })
            .map(|(n, _)| n)
            .collect::<Vec<_>>();
        let parents = project
            .policy
            .pins
            .iter()
            .filter(|(_, other)| other["dependencies"].get(alias).is_some())
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        let mut record = pin.clone();
        record["name"] = json!(alias);
        record["exports"] = json!(exports);
        record["used_by"] = json!(callers);
        record["required_by"] = json!(parents);
        record["direct"] = json!(project.policy.direct.contains(alias));
        packages.push(record);
    }
    if name.is_some() && packages.is_empty() {
        return Err("unknown package".into());
    }
    Ok(
        json!({"schema":1,"project":project.name,"toolchain":config["toolchain"],"packages":packages}),
    )
}

fn change(root: &Path, action: &str, name: &str, source: Option<&str>, dry: bool) -> Result<Value> {
    const LIMIT: usize = 64 * 1024;
    let manifest = root.join("keel.json");
    if manifest.is_symlink() {
        return Err("refusing to edit a symlink manifest".into());
    }
    let _guard = if dry {
        None
    } else {
        Some(files::EditLock::acquire(&manifest)?)
    };
    let original = files::read(&manifest, LIMIT)?;
    let mut config: Value = serde_json::from_str(&original).map_err(|e| e.to_string())?;
    if !config.is_object() {
        return Err("expected manifest object".into());
    }
    if config.get("dependencies").is_none() {
        config["dependencies"] = json!({});
    }
    let deps = config["dependencies"]
        .as_object_mut()
        .ok_or("expected dependency map")?;
    if action == "add" {
        if deps.contains_key(name) {
            return Err("package already declared".into());
        }
        deps.insert(name.to_owned(), json!(source));
    } else if !deps.contains_key(name) && action != "update" {
        return Err("unknown package".into());
    } else if action == "remove" {
        deps.remove(name);
    }
    let proposed = format!("{}\n", serde_json::to_string_pretty(&config).unwrap());
    if proposed.len() > LIMIT {
        return Err("manifest exceeds 64 KiB".into());
    }
    let (_, plan) = Project::prepare(root, true, Some(&proposed))?;
    let (lock, contents) = plan.ok_or("package change requires a project")?;
    if lock.is_symlink() {
        return Err("refusing to edit a symlink lock".into());
    }
    let before: Value = if lock.exists() {
        serde_json::from_str(&files::read(&lock, files::SOURCE_LIMIT)?)
            .map_err(|e| e.to_string())?
    } else {
        json!({"schema":1,"packages":{}})
    };
    let after: Value = serde_json::from_str(&contents).map_err(|e| e.to_string())?;
    if action == "update" && after["packages"].get(name).is_none() {
        return Err("unknown package".into());
    }
    let old = before["packages"]
        .as_object()
        .ok_or("invalid package lock")?;
    let new = after["packages"]
        .as_object()
        .ok_or("invalid proposed lock")?;
    let mut changes = Vec::new();
    for alias in old
        .keys()
        .chain(new.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        if old.get(alias) == new.get(alias) {
            continue;
        }
        // Allow new or removed descendants, never repin a different
        // package already in use. Unrelated graph drift fails closed.
        if alias != name
            && (old.contains_key(alias) && new.contains_key(alias)
                || !reachable(old, name, alias) && !reachable(new, name, alias))
        {
            return Err("package_lock_mismatch: unrelated pins changed, review keel.lock".into());
        }
        changes.push(json!({"name":alias,"before":old.get(alias),"after":new.get(alias)}));
    }
    let report = json!({"schema":1,"status":if dry{"PREVIEW"}else{"LOCKED"},"action":action,"name":name,"before":old.get(name),"after":new.get(name),"changes":changes});
    if !dry {
        let permissions = fs::metadata(&manifest)
            .map_err(|e| e.to_string())?
            .permissions();
        if files::read(&manifest, LIMIT)? != original {
            return Err("manifest changed during review".into());
        }
        if action != "update" {
            files::atomic_write(&manifest, proposed.as_bytes(), Some(permissions.clone()))?;
        }
        if let Err(error) = files::atomic_write(&lock, contents.as_bytes(), None) {
            if action != "update" {
                files::atomic_write(&manifest, original.as_bytes(), Some(permissions))?;
            }
            return Err(error);
        }
    }
    Ok(report)
}

fn reachable(pins: &serde_json::Map<String, Value>, name: &str, target: &str) -> bool {
    let mut todo = vec![name];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(n) = todo.pop() {
        if !seen.insert(n) {
            continue;
        }
        if let Some(nodes) = pins.get(n).and_then(|p| p["dependencies"].as_object()) {
            if nodes.contains_key(target) {
                return true;
            }
            todo.extend(nodes.keys().map(String::as_str));
        }
    }
    false
}

pub fn validate(source: &str, alias: &str, relative: &str) -> Result<crate::Program> {
    let unit = crate::syntax::parse(source)
        .map_err(|e| format!("{relative}:{}: {}", e.line, e.message))?;
    if !unit.tests.is_empty()
        || !unit.types.is_empty()
        || !unit.functions.iter().any(|f| f.public)
        || unit
            .functions
            .iter()
            .any(|f| f.name.split_once('.').map(|p| p.0) != Some(alias))
    {
        return Err(format!(
            "{relative}: expected package {alias} with at least one pub fn and no other declarations"
        ));
    }
    Ok(unit)
}

// Fetching is an explicit staging step. Ordinary project loads, tests and
// lockfile updates never fetch or execute an installer.
fn download(url: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut cmd = std::process::Command::new("curl");
    cmd.args([
        "-q",
        "--silent",
        "--show-error",
        "--fail",
        "--proto",
        "=https",
        "--max-time",
        "25",
        "--max-filesize",
        "65536",
        "--url",
        url,
    ]);
    let result = crate::process::capture_output(&mut cmd, 30_000, 256, Some(&mut bytes))?;
    if !result.status.success() || result.timed_out || result.truncated {
        return Err("package fetch failed, timed out or exceeded 64 KiB".into());
    }
    Ok(bytes)
}

fn vendor(
    root: &Path,
    name: &str,
    remote: &str,
    expected: &str,
    dry: bool,
    fetch: impl FnOnce(&str) -> Result<Vec<u8>>,
) -> Result<Value> {
    use std::io::Write;
    fn hex(s: &str, n: usize) -> bool {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }
    fn component(s: &str) -> bool {
        !s.is_empty()
            && !s.starts_with('.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    }
    let invalid = "expected NAME OWNER/REPO@40_HEX_COMMIT/path.keel 64_HEX_SHA256";
    let (repository, path) = remote.split_once('@').ok_or(invalid)?;
    let (owner, repo) = repository.split_once('/').ok_or(invalid)?;
    let (commit, file) = path.split_once('/').ok_or(invalid)?;
    if !name.starts_with(|c: char| c.is_ascii_lowercase())
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !component(owner)
        || !component(repo)
        || !hex(commit, 40)
        || !file.ends_with(".keel")
        || !file.split('/').all(component)
        || !hex(expected, 64)
    {
        return Err(invalid.into());
    }
    if !root.join("keel.json").is_file() {
        return Err("expected a project directory".into());
    }
    let dir = root.join("vendor");
    let relative = format!("vendor/{name}.keel");
    let target = root.join(&relative);
    if dir.is_symlink() || target.symlink_metadata().is_ok() {
        return Err("refusing symlink vendor directory or existing package file".into());
    }
    let url = format!("https://raw.githubusercontent.com/{owner}/{repo}/{commit}/{file}");
    let bytes = fetch(&url)?;
    if bytes.len() > 65536 || crate::cache::digest(&bytes) != expected {
        return Err("package checksum or size mismatch".into());
    }
    let source = std::str::from_utf8(&bytes).map_err(|_| "expected UTF-8 source")?;
    validate(source, name, file)?;
    if !dry {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if dir.is_symlink() {
            return Err("vendor directory changed".into());
        }
        let mut out = fs::File::create_new(&target).map_err(|e| e.to_string())?;
        if let Err(error) = out.write_all(&bytes).and_then(|()| out.sync_all()) {
            let _ = fs::remove_file(&target);
            return Err(error.to_string());
        }
    }
    Ok(
        json!({"status":if dry{"PREVIEW"}else{"FETCHED"},"path":relative,"source":remote,"sha256":expected,"activated":false,"next":format!("Review {relative}, then run keel pkg add {name} {relative} --dry-run")}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fetching_requires_an_immutable_source_and_independent_checksum() {
        let tmp = crate::Temp::new().unwrap();
        let root = &tmp.0;
        fs::write(root.join("keel.json"), "{}").unwrap();
        let remote = format!("example/library@{}/lib/utils.keel", "a".repeat(40));
        let bytes = b"package utils { pub fn value() -> Int { return 5 } }";
        let hash = crate::cache::digest(bytes);
        let fetch = |url: &str| {
            assert_eq!(
                url,
                format!(
                    "https://raw.githubusercontent.com/example/library/{}/lib/utils.keel",
                    "a".repeat(40)
                )
            );
            Ok(bytes.to_vec())
        };
        for bad in [
            "example/library@main/lib/utils.keel",
            &remote.replace("lib/", "../"),
            &remote.replace("lib/", "lib%2f"),
            &remote.replace("example/", "example:80/"),
        ] {
            assert!(
                vendor(root, "utils", bad, &hash, false, |_| panic!(
                    "network before validation"
                ))
                .is_err()
            );
        }
        assert!(vendor(root, "utils", &remote, &"0".repeat(64), false, fetch).is_err());
        assert!(vendor(root, "wrong", &remote, &hash, false, fetch).is_err());
        vendor(root, "utils", &remote, &hash, true, fetch).unwrap();
        assert!(!root.join("vendor").exists());
        vendor(root, "utils", &remote, &hash, false, fetch).unwrap();
        assert_eq!(fs::read(root.join("vendor/utils.keel")).unwrap(), bytes);
        assert!(vendor(root, "utils", &remote, &hash, false, fetch).is_err());
        assert_eq!(fs::read_to_string(root.join("keel.json")).unwrap(), "{}");
    }
}
