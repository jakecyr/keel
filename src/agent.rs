use crate::{Result, files};
use serde_json::{Value, json};
use std::path::Path;
pub const GUIDE: &str = include_str!("../docs/agent-language.md");
pub const INSTRUCTIONS: &str = "<!-- keel:agent-guide:start -->\n## Keel development\n\nStart with `keel agent context . --compact --json`. Use `keel agent search QUERY` to find offline guides or `keel agent context . --json` for the full reference. For a focused change use\n`keel agent context . --symbol FUNCTION --json`. The installed compiler provides\nthe supported-language reference: `keel agent spec language`,\n`keel agent spec collections`, `keel agent spec stdlib`, `keel agent spec protocol`, and `keel api BUILTIN --json`.\nUse `keel agent commands --json` to discover tools.\n\nUse current revisions for `keel edit . --request edit.json --json`. Preserve\napproved contracts, assertions, helper oracles, expected results, and generator domains.\nDuring edits, `keel test . --affected-by FUNCTION --engine reference --json` runs a subset.\nValidate with `keel fmt . --check`, `keel check . --json`, `keel lint . --json`,\nand `keel test . --engine both --json`, or run `keel verify . --json` for all four checks. TESTED is sampled evidence; UNKNOWN,\nBLOCKED, and INCOMPLETE are not success. Ask the user before expanding runtime\nauthority in keel.policy.json. Ordinary source edits and Git review still work.\n<!-- keel:agent-guide:end -->\n";
pub fn merge_instructions(existing: &str) -> Result<String> {
    let start = "<!-- keel:agent-guide:start -->";
    let end = "<!-- keel:agent-guide:end -->";
    if existing.matches(start).count() > 1 || existing.matches(end).count() > 1 {
        return Err(
            "duplicate or nested Keel-managed instruction markers; repair before init".into(),
        );
    }
    match (existing.find(start), existing.find(end)) {
        (Some(a), Some(b)) if b > a => {
            let mut out = existing.to_string();
            out.replace_range(a..b + end.len(), INSTRUCTIONS.trim_end());
            Ok(out)
        }
        (None, None) => Ok(format!(
            "{}{}{}",
            existing,
            if existing.is_empty() || existing.ends_with("\n\n") {
                ""
            } else if existing.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            },
            INSTRUCTIONS
        )),
        _ => Err("unbalanced Keel-managed instruction markers; repair them before init".into()),
    }
}
pub fn commands() -> Value {
    json!({"schema":1,"commands":[
        {"command":"keel agent context [PROJECT] --compact [--symbol NAME] --json","purpose":"Read a small revision-bound project map, or a single implementation with callers and affected tests"},
        {"command":"keel agent search QUERY","purpose":"Search installed guides offline"},
        {"command":"keel pkg list|info|search|why|add|remove|update|fetch --project DIR","purpose":"Inspect local packages or preview a pin change with --dry-run"},
        {"command":"keel test PROJECT --list [--affected-by NAME] --json","purpose":"Plan a selection without running it"},
        {"command":"keel bench PROJECT --function NAME --input INT --expect INT --iterations N --json","purpose":"Check and time a pure integer function"},
        {"command":"keel bench PROJECT --samples N --json","purpose":"Time a bounded stdout-only native application with consistent output"},
        {"command":"keel verify PROJECT [--workspace] --json","purpose":"Require formatting, checks, lint and fresh tests in both engines"},
        {"command":"keel init PATH","purpose":"Initialize project; preserve existing instructions"},
        {"command":"keel agent context [PROJECT] [--symbol NAME] --json","purpose":"Get supported syntax, APIs, tools and task context"},
        {"command":"keel agent spec language|collections|stdlib|protocol|packages","purpose":"Read versioned offline reference"},
        {"command":"keel api BUILTIN --json","purpose":"Retrieve exact built-in signature"},
        {"command":"keel check PROJECT --json","purpose":"Check syntax/types/ownership/effects"},
        {"command":"keel lint PROJECT [--deny-warnings] --json","purpose":"Report unused bindings and effects"},
        {"command":"keel fmt PROJECT [--check]","purpose":"Format indentation without changing string bytes"},
        {"command":"keel test PROJECT --engine native|reference|both --json","purpose":"Execute examples/properties with explicit evidence"},
        {"command":"keel test PROJECT [--affected-by FUNCTION | --since BASELINE] --engine both --json","purpose":"Run tests reaching a function or affected by changes since a baseline file/project. Omit selectors for final validation."},
        {"command":"keel test PROJECT --filter NAME --trace --json","purpose":"Return bounded reference execution events for the final or failing case"},
        {"command":"keel test PROJECT --filter NAME --input JSON --engine both --json","purpose":"Replay one structured property or model input within its declared domain"},
        {"command":"keel test PROJECT --engine both --incremental --summary --json","purpose":"Rerun selected cases with a checked local worker, preserving failure details"},
        {"command":"keel test PROJECT --engine both --incremental --reuse-tests --json","purpose":"Reuse objects and labeled past passes during development. Omit both flags for final validation."},
        {"command":"keel test PROJECT --engine both --profile --json","purpose":"Measure CLI phases and reference calls, steps and owned bytes"},
        {"command":"keel run PROJECT --profile","purpose":"Count native function calls and allocation requests on stderr"},
        {"command":"keel lock PROJECT --json","purpose":"Pin reviewed local package sources in keel.lock. Review changes before updating."},
        {"command":"keel build PROJECT --target wasm -o build/kernel.wasm --json","purpose":"Export pure, concrete scalar pub functions to an import-free WebAssembly library"},
        {"command":"keel build PROJECT -o build/app","purpose":"Compile a standalone native executable"},
        {"command":"keel run PROJECT --policy keel.policy.json","purpose":"Build and run with separately supplied authority"},
        {"command":"keel edit PROJECT --request edit.json --json","purpose":"Validate and atomically replace implementation bodies"},
        {"command":"keel review PROJECT --against BASELINE --json","purpose":"Compare interfaces/effects/test changes"},
        {"command":"keel explain PROJECT --offset N --json","purpose":"Expand source-linked diagnostics"},
        {"command":"keel serve --max-cache-mib 64","purpose":"Persistent JSON-lines checking and inspection"},
        {"command":"keel doctor --json","purpose":"Check native compiler and platform capabilities"}
    ]})
}
pub fn execute(args: &[String]) -> Result<Value> {
    let action = args.get(1).map(String::as_str).unwrap_or("context");
    if action == "search" {
        return search(&args[2..]);
    }
    if action == "commands" {
        if args.iter().skip(2).any(|a| a != "--json") {
            return Err("usage: keel agent commands [--json]".into());
        }
        return Ok(commands());
    }
    if action == "spec" {
        let topic = args
            .get(2)
            .filter(|s| !s.starts_with('-'))
            .map(String::as_str)
            .unwrap_or("language");
        let start = if args.get(2).is_some_and(|s| !s.starts_with('-')) {
            3
        } else {
            2
        };
        if args.iter().skip(start).any(|a| a != "--json") {
            return Err(
                "usage: keel agent spec [language|collections|stdlib|protocol|packages] [--json]"
                    .into(),
            );
        }
        let content = match topic {
            "packages" => include_str!("../docs/packages.md"),
            "language" => GUIDE,
            "collections" => include_str!("../docs/features.md"),
            "stdlib" => include_str!("../docs/stdlib.md"),
            "protocol" => include_str!("../docs/agent-protocol.md"),
            _ => {
                return Err(
                    "unknown spec topic; use language, collections, stdlib, protocol, or packages"
                        .into(),
                );
            }
        };
        return Ok(
            json!({"schema":1,"version":env!("CARGO_PKG_VERSION"),"topic":topic,"content":content}),
        );
    }
    if action != "context" {
        return Err("agent subcommands: context, spec, commands, search".into());
    }
    let path = args.get(2).filter(|s| !s.starts_with('-'));
    let first = if path.is_some() { 3 } else { 2 };
    let mut inspect_args = vec![
        "inspect".into(),
        path.cloned().unwrap_or_else(|| "<bootstrap>".into()),
    ];
    let compact = args[first..]
        .iter()
        .filter(|a| a.as_str() == "--compact")
        .count();
    if compact > 1 {
        return Err("duplicate option --compact".into());
    }
    inspect_args.extend(
        args[first..]
            .iter()
            .filter(|a| a.as_str() != "--compact")
            .cloned(),
    );
    crate::cli::validate(&inspect_args)?;
    if compact == 1 {
        return map(path, &inspect_args);
    }
    let mut context = json!({"schema":1,"version":env!("CARGO_PKG_VERSION"),"language_reference":GUIDE,"commands":commands()["commands"],"project":null,"incomplete":false,"unsupported":["recursive or generic data declarations and trait bounds","async functions, detached tasks and channels","Cranelift","host capability objects and distributed simulation","formal proof and production certification"]});
    if let Some(path) = path {
        let project = match crate::project::Project::load(Path::new(path)) {
            Ok(project) => project,
            Err(message) => {
                context["status"] = json!("FAILED");
                context["diagnostics"] =
                    json!({"status":"FAILED","kind":"project_load","message":message});
                return Ok(context);
            }
        };
        context["project"] = json!({"name":project.name,"manifest":project.manifest,"files":project.parts.iter().map(|p|json!({"path":p.path,"acceptance_protected":p.protected})).collect::<Vec<_>>(),"source_bytes":project.source.len(),"source_limit_bytes":files::SOURCE_LIMIT});
        match crate::checked(&project.source) {
            Ok((p, a)) => {
                let mut bundle = crate::inspect(&project.source, &p, &a, &inspect_args)?;
                project.annotate(&mut bundle);
                context["incomplete"] = bundle["incomplete"].clone();
                context["context"] = bundle;
            }
            Err(mut diagnostic) => {
                project.annotate(&mut diagnostic);
                context["status"] = json!("FAILED");
                context["diagnostics"] = diagnostic;
            }
        }
    } else if crate::option(&inspect_args, "--symbol")?.is_some() {
        return Err("--symbol requires a project/file path".into());
    }
    Ok(context)
}

fn search(args: &[String]) -> Result<Value> {
    let mut terms = Vec::new();
    for word in args {
        if word == "--json" {
            continue;
        }
        if word.starts_with('-') {
            return Err("usage: keel agent search QUERY [--json]".into());
        }
        terms.extend(word.split_whitespace().map(str::to_lowercase));
    }
    if terms.is_empty() || terms.len() > 12 {
        return Err("expected 1 to 12 search terms".into());
    }
    let mut hits = Vec::new();
    for (topic, doc) in [
        ("language", GUIDE),
        ("collections", include_str!("../docs/features.md")),
        ("stdlib", include_str!("../docs/stdlib.md")),
        ("protocol", include_str!("../docs/agent-protocol.md")),
        ("packages", include_str!("../docs/packages.md")),
    ] {
        let mut heading = "";
        for (i, line) in doc.lines().enumerate() {
            if line.starts_with('#') {
                heading = line.trim_start_matches('#').trim();
            }
            if line.is_empty() {
                continue;
            }
            let text = line.to_lowercase();
            if terms.iter().all(|term| text.contains(term)) {
                let score = terms
                    .iter()
                    .filter(|term| text.contains(&format!("`{term}")))
                    .count();
                hits.push((std::cmp::Reverse(score),json!({"topic":topic,"section":heading,"line":i+1,"text":line.trim().chars().take(220).collect::<String>()})));
            }
        }
    }
    hits.sort_by_key(|x| x.0);
    Ok(
        json!({"schema":1,"matches":hits.len(),"results":hits.into_iter().take(10).map(|(_,v)|v).collect::<Vec<_>>() }),
    )
}

fn map(path: Option<&String>, args: &[String]) -> Result<Value> {
    let selected = crate::option(args, "--symbol")?;
    let limit = crate::numeric(args, "--max-chars", 3000usize)?;
    let Some(path) = path else {
        if selected.is_some() {
            return Err("--symbol requires a project/file path".into());
        }
        return Ok(
            json!({"schema":1,"version":env!("CARGO_PKG_VERSION"),"start":"keel agent context . --compact --json","lookup":"keel agent search QUERY","focus":"keel test . --affected-by NAME --engine reference --summary","validate":"keel verify . --summary"}),
        );
    };
    let project = crate::project::Project::load(Path::new(path))?;
    let source = &project.source;
    let (program, analysis) = match crate::checked(source) {
        Ok(v) => v,
        Err(mut diagnostic) => {
            project.annotate(&mut diagnostic);
            return Ok(diagnostic);
        }
    };
    let mut out = json!({"schema":1,"project":project.name,"revision":crate::revision(source),"holes":analysis.holes,"test_count":program.tests.len()});
    if let Some(name) = selected {
        if let Some((id, ty)) = program
            .types
            .iter()
            .enumerate()
            .find(|(_, t)| t.name == name)
            && !program.functions.iter().any(|f| f.name == name)
        {
            out["type"] = json!(ty);
            out["type_id"] = json!(id);
            out["member_types"] = json!(
                ty.members
                    .iter()
                    .filter_map(|(_, ty)| match ty {
                        crate::syntax::Type::Named(i) =>
                            Some((i.to_string(), &program.types[*i].name)),
                        _ => None,
                    })
                    .collect::<std::collections::BTreeMap<_, _>>()
            );
            out["incomplete"] = json!(false);
            return Ok(out);
        }
        let mut inspect = args.to_vec();
        if crate::option(args, "--max-chars")?.is_none() {
            inspect.extend(["--max-chars".into(), limit.to_string()]);
        }
        let mut report = crate::inspect(source, &program, &analysis, &inspect)?;
        out["function"] = report["functions"][0].take();
        out["affected_tests"] = report["affected_tests"].take();
        out["incomplete"] = report["incomplete"].take();
        let f = program
            .functions
            .iter()
            .find(|f| f.name == name)
            .ok_or("symbol not found")?;
        out["offset"] = json!(f.start);
        out["protected"] = json!(project.at(f.start).is_some_and(|p| p.protected));
    } else {
        let mut budget = limit;
        let signatures = program
            .functions
            .iter()
            .map(|f| source[f.start..f.body_start].trim())
            .take_while(|sig| {
                if let Some(n) = budget.checked_sub(sig.chars().count()) {
                    budget = n;
                    true
                } else {
                    false
                }
            })
            .collect::<Vec<_>>();
        out["incomplete"] = json!(signatures.len() < program.functions.len());
        out["signatures"] = json!(signatures);
        out["function_count"] = json!(program.functions.len());
        out["types"] = json!(program.types.iter().map(|t| &t.name).collect::<Vec<_>>());
    }
    project.annotate(&mut out);
    Ok(out)
}

// Keep every failure, model result, cache label and mismatch. Only the
// repetitive successful rows are counted instead of echoed twice.
pub fn summarize(report: &mut Value) {
    if let Some(reference) = report
        .get_mut("differential")
        .and_then(|d| d.get_mut("reference"))
    {
        summarize(reference);
    }
    if let Some(rows) = report.get_mut("tests").and_then(Value::as_array_mut) {
        let total = rows.len();
        let cached = rows.iter().filter(|t| t["cached"] == true).count();
        let cases = rows.iter().filter_map(|t| t["cases"].as_u64()).sum::<u64>();
        let passed = rows.iter().filter(|t| t["status"] == "TESTED").count();
        rows.retain(|t| t["status"] != "TESTED" || !t["model"].is_null());
        report["summary"] =
            json!({"total":total,"passed":passed,"cached":cached,"reported_cases":cases});
    }
}
