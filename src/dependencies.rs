//! Offline resolution of a project-local package graph. Every file, including
//! descriptor files, is an input and every edge is included in the lock.
use crate::{
    Result, cache, files, packages,
    project::{Part, Project},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

pub type Edges = BTreeMap<String, String>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    schema: u32,
    name: String,
    sources: Vec<String>,
    #[serde(default)]
    dependencies: Edges,
}

#[derive(Default)]
pub struct Policy {
    pub pins: BTreeMap<String, Value>,
    pub normal: BTreeSet<String>,
    pub grants: Option<BTreeMap<String, Vec<String>>>,
    pub direct: BTreeSet<String>,
}

impl Policy {
    pub fn validate(&self, analysis: &crate::Analysis) -> Result<()> {
        for (caller, calls) in &analysis.calls {
            if caller.starts_with("test:") {
                continue;
            }
            let parent = caller.split_once('.').map(|(n, _)| n);
            for call in calls {
                let Some((child, _)) = call.split_once('.') else {
                    continue;
                };
                if !self.pins.contains_key(child) || parent == Some(child) {
                    continue;
                }
                if !self.normal.contains(child)
                    && parent.is_none_or(|p| !self.pins.contains_key(p) || self.normal.contains(p))
                {
                    return Err(format!(
                        "test_dependency: {caller} cannot use {child} outside tests"
                    ));
                }
                if let Some(pin) = parent.and_then(|n| self.pins.get(n))
                    && pin
                        .get("dependencies")
                        .is_some_and(|deps| deps.get(child).is_none())
                {
                    return Err(format!("undeclared dependency: {caller} calls {child}"));
                }
            }
        }
        Ok(())
    }
}

pub struct Resolver<'a> {
    pub root: &'a Path,
    pub project: &'a mut Project,
    pub seen: &'a mut BTreeSet<PathBuf>,
    pub active: BTreeSet<String>,
}
impl Resolver<'_> {
    fn read(&mut self, relative: &str, limit: usize) -> Result<(PathBuf, String)> {
        let path = Path::new(relative);
        if path.is_absolute() || path.components().any(|p| matches!(p, Component::ParentDir)) {
            return Err("package paths must stay inside the project".into());
        }
        let path =
            fs::canonicalize(self.root.join(path)).map_err(|e| format!("{relative}: {e}"))?;
        if !path.starts_with(self.root)
            || !self.seen.insert(path.clone())
            || files::aliases(&self.root.join("keel.lock"), &path)
        {
            return Err(format!(
                "duplicate, reserved or escaping package path: {relative}"
            ));
        }
        let text = files::read(&path, limit)?;
        self.project.inputs.push(path.clone());
        Ok((path, text))
    }
    fn append(&mut self, path: PathBuf, source: String) -> Result<()> {
        let start = self.project.source.len();
        self.project.source.push_str(&source);
        let end = self.project.source.len();
        self.project.source.push('\n');
        if self.project.source.len() > files::SOURCE_LIMIT {
            return Err("project exceeds 4 MiB source limit".into());
        }
        self.project.parts.push(Part {
            path,
            source,
            start,
            end,
            protected: true,
            dependency: true,
        });
        Ok(())
    }
    pub fn resolve(&mut self, name: &str, relative: &str, normal: bool) -> Result<()> {
        if let Some(pin) = self.project.policy.pins.get(name) {
            if pin["path"] != relative {
                return Err(format!("conflicting sources for package {name}"));
            }
            return Ok(());
        }
        if self.active.len() >= 32 || self.project.policy.pins.len() + self.active.len() >= 256 {
            return Err("package graph exceeds 32 levels or 256 packages".into());
        }
        if !self.active.insert(name.to_owned()) {
            return Err(format!("package cycle at {name}"));
        }
        if !name.starts_with(|c: char| c.is_ascii_lowercase())
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err("invalid package alias".into());
        }
        let descriptor = relative.ends_with(".package.json");
        let (path, source) = if let Some(builtin) = relative.strip_prefix("keel:") {
            if builtin != name {
                return Err("bundled package name must match its alias".into());
            }
            (PathBuf::from(relative), packages::bundled(name)?.to_owned())
        } else {
            self.read(
                relative,
                if descriptor {
                    65536
                } else {
                    files::SOURCE_LIMIT
                },
            )?
        };
        let mut pin = json!({"path":relative,"sha256":cache::digest(source.as_bytes())});
        let start = if descriptor {
            let package: Descriptor =
                serde_json::from_str(&source).map_err(|e| format!("{relative}: {e}"))?;
            if package.schema != 1
                || package.name != name
                || !(1..=128).contains(&package.sources.len())
            {
                return Err(
                    "package descriptor needs schema 1, matching name and 1..128 sources".into(),
                );
            }
            for (child, source) in &package.dependencies {
                self.resolve(child, source, normal)?;
            }
            pin["dependencies"] = json!(package.dependencies);
            let mut sources = Vec::new();
            let start = self.project.source.len();
            self.project
                .source
                .push_str(&format!("package {name} {{\n"));
            for file in package.sources {
                let (path, body) = self.read(&file, files::SOURCE_LIMIT)?;
                // Each file is a complete sequence of functions. Never let one
                // file close the namespace or finish another file's declaration.
                let unit = crate::syntax::parse(&body)
                    .map_err(|e| format!("{file}:{}: {}", e.line, e.message))?;
                if !unit.tests.is_empty()
                    || !unit.types.is_empty()
                    || unit.functions.is_empty()
                    || unit.functions.iter().any(|f| f.name.contains('.'))
                {
                    return Err(format!("{file}: expected plain package functions"));
                }
                sources.push(json!({"path":file,"sha256":cache::digest(body.as_bytes())}));
                self.append(path, body)?;
            }
            self.project.source.push_str("}\n");
            pin["sources"] = json!(sources);
            start
        } else {
            let start = self.project.source.len();
            self.append(path, source)?;
            start
        };
        let unit = packages::validate(&self.project.source[start..], name, relative)?;
        if let Some(policy) = &self.project.policy.grants {
            let allowed = policy.get(name).cloned().unwrap_or_default();
            for effect in unit.functions.iter().flat_map(|f| &f.effects) {
                if !allowed.contains(effect) {
                    return Err(format!("package_grant: {name} requires {effect}"));
                }
            }
            pin["grants"] = json!(allowed);
        }
        if normal {
            self.project.policy.normal.insert(name.into());
        } else {
            pin["test_only"] = json!(true);
        }
        self.project.policy.pins.insert(name.into(), pin);
        self.active.remove(name);
        Ok(())
    }
}
