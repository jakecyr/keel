//! Strict, read-only acceptance checks. No filters, cache or automatic repairs.
use crate::{
    Analysis, Program, Result, agent, checked, files, format, lint, project::Project, revision,
    test_engine,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path},
};

pub fn project(
    project: &Project,
    program: &Program,
    analysis: &Analysis,
    args: &[String],
) -> Result<Value> {
    let source = &project.source;
    let lint = lint::run(source, program, true);
    let changed = project
        .parts
        .iter()
        .filter(|p| !p.dependency && format::source(&p.source) != p.source)
        .map(|p| &p.path)
        .collect::<Vec<_>>();
    if !analysis.holes.is_empty() || lint["status"] == "FAILED" || !changed.is_empty() {
        return Ok(
            json!({"status":"FAILED","revision":revision(source),"format_required":changed,"holes":analysis.holes,"diagnostics":lint["diagnostics"],"executed":0}),
        );
    }
    let mut fresh = args.to_vec();
    fresh.extend(["--engine".into(), "both".into()]);
    let mut verified = test_engine(source, program, analysis, &fresh)?;
    verified["checks"] = json!(["format", "types", "lint", "native", "reference"]);
    Ok(verified)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Workspace {
    schema: u32,
    members: Vec<String>,
}

fn member(path: &Path, args: &[String]) -> Result<Value> {
    let loaded = Project::load(path)?;
    let mut result = match checked(&loaded.source) {
        Err(diagnostic) => diagnostic,
        Ok((program, analysis)) => project(&loaded, &program, &analysis, args)?,
    };
    if args.iter().any(|s| s == "--summary") {
        agent::summarize(&mut result);
    }
    loaded.annotate(&mut result);
    Ok(result)
}

pub fn workspace(root: &Path, args: &[String]) -> Result<Value> {
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let manifest = root.join("keel.workspace.json");
    let config: Workspace = serde_json::from_str(&files::read(&manifest, 65536)?)
        .map_err(|e| format!("invalid workspace: {e}"))?;
    if config.schema != 1 || !(1..=128).contains(&config.members.len()) {
        return Err("workspace requires schema 1 and 1..128 members".into());
    }
    let mut seen = BTreeSet::new();
    let mut members = Vec::new();
    for name in config.members {
        let path = Path::new(&name);
        if name.is_empty()
            || path.is_absolute()
            || path.components().any(|c| c == Component::ParentDir)
        {
            return Err("expected a workspace-relative directory".into());
        }
        let path = fs::canonicalize(root.join(path)).map_err(|e| format!("{name}: {e}"))?;
        if !path.starts_with(&root)
            || !path.is_dir()
            || path.join("keel.json").is_symlink()
            || !seen.insert(path.clone())
        {
            return Err(format!(
                "duplicate, invalid or escaping workspace member: {name}"
            ));
        }
        members.push((name, path));
    }
    let mut reports = Vec::new();
    let mut status = "TESTED";
    for (name, path) in members {
        let result =
            member(&path, args).unwrap_or_else(|error| json!({"status":"FAILED","message":error}));
        match result["status"].as_str() {
            Some("TESTED") => (),
            Some("UNKNOWN" | "BLOCKED" | "INCOMPLETE") if status != "FAILED" => status = "UNKNOWN",
            _ => status = "FAILED",
        }
        reports.push(json!({"member":name,"result":result}));
    }
    Ok(json!({"schema":1,"status":status,"members":reports}))
}
