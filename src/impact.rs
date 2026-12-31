//! Select checked declarations before dispatching either test engine.
//! Edges include contracts and named callbacks. There is no dynamic dispatch.
use crate::{Analysis, Program, Result, option, project::Project, revision, syntax::Test};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

type Names = BTreeSet<String>;

/// Traverse callers once, including cycles. A test can have any string name,
/// whereas a function identifier cannot contain the "test:" prefix.
pub fn affected(analysis: &Analysis, functions: &Names) -> Names {
    let mut callers = BTreeMap::<&str, Vec<&str>>::new();
    for (caller, callees) in &analysis.calls {
        for callee in callees {
            callers.entry(callee).or_default().push(caller);
        }
    }
    let mut pending: Vec<_> = functions.iter().map(String::as_str).collect();
    let mut visited = BTreeSet::new();
    let mut tests = Names::new();
    while let Some(name) = pending.pop() {
        if !visited.insert(name) {
            continue;
        }
        if let Some(test) = name.strip_prefix("test:") {
            tests.insert(test.to_owned());
        } else if let Some(edges) = callers.get(name) {
            pending.extend(edges);
        }
    }
    tests
}

pub struct Selection {
    pub program: Program,
    pub analysis: Analysis,
    pub report: Value,
}

/// Keep the union of the selected tests' dependencies. In particular, an
/// unrelated host adapter must not introduce a pkg-config dependency here.
pub(crate) fn subset(
    program: &Program,
    analysis: &Analysis,
    names: Names,
    mut report: Value,
) -> Selection {
    let tests: Vec<Test> = program
        .tests
        .iter()
        .filter(|t| names.contains(&t.name))
        .cloned()
        .collect();
    let mut pending: Vec<_> = tests.iter().map(|t| format!("test:{}", t.name)).collect();
    let mut reachable = Names::new();
    let mut calls = BTreeMap::new();
    while let Some(name) = pending.pop() {
        if reachable.insert(name.clone())
            && let Some(edges) = analysis.calls.get(&name)
        {
            pending.extend(edges.iter().cloned());
            calls.insert(name, edges.clone());
        }
    }
    let functions = program
        .functions
        .iter()
        .filter(|f| reachable.contains(&f.name))
        .cloned()
        .collect();
    report["selected"] = json!(tests.len());
    report["total"] = json!(program.tests.len());
    report["omitted"] = json!(program.tests.len() - tests.len());
    Selection {
        program: Program {
            types: program.types.clone(),
            functions,
            tests,
        },
        // Preserve whole-source holes and original offsets for diagnostics.
        analysis: Analysis {
            calls,
            holes: analysis.holes.clone(),
            ..Analysis::default()
        },
        report,
    }
}

fn since(
    source: &str,
    program: &Program,
    analysis: &Analysis,
    baseline: &str,
) -> Result<(Names, Value)> {
    let old_source = Project::load(Path::new(baseline))?.source;
    let (old, _) = crate::checked(&old_source).map_err(|d| {
        format!(
            "invalid --since baseline: {}",
            d["diagnostics"][0]["message"]
        )
    })?;
    let mut previous: BTreeMap<_, _> = old
        .functions
        .iter()
        .map(|f| (&f.name, &old_source[f.start..f.end]))
        .collect();
    let mut changed = Names::new();
    for f in &program.functions {
        if previous.remove(&f.name) != Some(&source[f.start..f.end]) {
            changed.insert(f.name.clone());
        }
    }
    // In a checked program, a deleted function cannot still have callers.
    // Any surviving caller that stopped calling it is itself changed.
    let mut names = affected(analysis, &changed);
    let types_changed = program.types != old.types;
    if types_changed {
        names.extend(program.tests.iter().map(|t| t.name.clone()));
    }
    let mut before: BTreeMap<_, _> = old
        .tests
        .iter()
        .map(|t| (&t.name, &old_source[t.at..t.end]))
        .collect();
    let mut changed_tests = Vec::new();
    for test in &program.tests {
        if before.remove(&test.name) != Some(&source[test.at..test.end]) {
            names.insert(test.name.clone());
            changed_tests.push(&test.name);
        }
    }
    Ok((
        names,
        json!({
            "mode":"since","types_changed":types_changed, "base_revision":revision(&old_source),
            "changed_functions":changed, "changed_tests":changed_tests,
            "removed_functions":previous.keys().collect::<Vec<_>>(),
            "removed_tests":before.keys().collect::<Vec<_>>(),
            "test_declarations_changed":!before.is_empty() || !changed_tests.is_empty()
        }),
    ))
}

pub fn select(
    source: &str,
    program: &Program,
    analysis: &Analysis,
    args: &[String],
) -> Result<Option<Selection>> {
    let (names, report) = match (
        option(args, "--filter")?,
        option(args, "--affected-by")?,
        option(args, "--since")?,
    ) {
        (None, None, None) => return Ok(None),
        (Some(filter), None, None) => {
            let exact = program.tests.iter().any(|t| t.name == filter);
            let names = program
                .tests
                .iter()
                .filter(|t| {
                    if exact {
                        t.name == filter
                    } else {
                        t.name.contains(&filter)
                    }
                })
                .map(|t| t.name.clone())
                .collect();
            (names, json!({"mode":"filter","filter":filter}))
        }
        (None, Some(name), None) => {
            if !program.functions.iter().any(|f| f.name == name) {
                return Err(format!("unknown function '{name}' for --affected-by"));
            }
            (
                affected(analysis, &Names::from([name.clone()])),
                json!({"mode":"affected_by","function":name}),
            )
        }
        (None, None, Some(path)) => since(source, program, analysis, &path)?,
        _ => return Err("choose only one of --filter, --affected-by, and --since".into()),
    };
    Ok(Some(subset(program, analysis, names, report)))
}
