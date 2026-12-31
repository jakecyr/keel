//! Structured domains shared by the runner. Both engines receive exactly the
//! same generated values. The evaluator and compiled program execute separately.
use crate::{
    Program, Result, Temp, TestOptions, eval, revision,
    syntax::{Diagnostic, Type},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub type Inputs = Vec<(String, Domain)>;
#[derive(Clone, Debug)]
pub enum Domain {
    Int(i64, i64),
    Bool,
    List(i64, i64, usize),
    Record(usize, Inputs),
}
fn width(lo: i64, hi: i64) -> usize {
    (hi as i128 - lo as i128 + 1).min(1_000_001) as usize
}
pub fn count(inputs: &Inputs) -> usize {
    inputs
        .iter()
        .fold(1usize, |n, (_, d)| n.saturating_mul(d.count()))
}
pub fn slots(inputs: &Inputs) -> usize {
    inputs
        .iter()
        .map(|(_, d)| match d {
            Domain::List(_, _, n) => 1 + n,
            Domain::Record(_, fields) => 1 + slots(fields),
            _ => 1,
        })
        .sum()
}
impl Domain {
    pub fn ty(&self) -> Type {
        match self {
            Self::Int(..) => Type::Int,
            Self::Bool => Type::Bool,
            Self::List(..) => Type::ListInt,
            Self::Record(id, _) => Type::Named(*id),
        }
    }
    fn count(&self) -> usize {
        match self {
            Self::Int(a, b) => width(*a, *b),
            Self::Bool => 2,
            Self::List(a, b, len) => (0..*len).fold(1usize, |n, _| {
                n.saturating_mul(width(*a, *b)).saturating_add(1)
            }),
            Self::Record(_, fields) => count(fields),
        }
    }
    // Each index identifies one value. Lists are ordered by length, then digits.
    fn at(&self, mut i: usize) -> Value {
        match self {
            Self::Int(lo, _) => json!(lo + i as i64),
            Self::Bool => json!(i != 0),
            Self::Record(_, fields) => enumerate(fields, i),
            Self::List(lo, hi, _) => {
                let base = width(*lo, *hi);
                let mut items = Vec::new();
                while i > 0 {
                    i -= 1;
                    items.push(*lo + (i % base) as i64);
                    i /= base;
                }
                json!(items)
            }
        }
    }
    fn sample(&self, seed: &mut u64, case: usize) -> Value {
        match self {
            Self::Int(lo, hi) => json!(eval::generated(seed, case, *lo, *hi)),
            Self::Bool => json!(eval::generated(seed, if case < 2 { case } else { 5 }, 0, 1) != 0),
            Self::Record(_, fields) => sample(fields, seed, case),
            Self::List(lo, hi, limit) => {
                let len = eval::generated(seed, if case < 2 { case } else { 5 }, 0, *limit as i64);
                json!(
                    (0..len)
                        .map(|i| eval::generated(
                            seed,
                            if case == 1 { i as usize } else { 5 },
                            *lo,
                            *hi
                        ))
                        .collect::<Vec<_>>()
                )
            }
        }
    }
    fn valid(&self, v: &Value) -> bool {
        match self {
            Self::Int(a, b) => v.as_i64().is_some_and(|i| *a <= i && i <= *b),
            Self::Bool => v.is_boolean(),
            Self::List(a, b, n) => v
                .as_array()
                .is_some_and(|l| l.len() <= *n && l.iter().all(|v| Self::Int(*a, *b).valid(v))),
            Self::Record(_, fields) => valid(fields, v),
        }
    }
    fn encode(&self, v: &Value, out: &mut Vec<u8>) {
        match self {
            Self::Int(..) => out.extend(v.as_i64().unwrap().to_ne_bytes()),
            Self::Bool => out.extend(i64::from(v.as_bool().unwrap()).to_ne_bytes()),
            Self::List(..) => {
                let list = v.as_array().unwrap();
                out.extend((list.len() as i64).to_ne_bytes());
                for x in list {
                    out.extend(x.as_i64().unwrap().to_ne_bytes());
                }
            }
            Self::Record(_, fields) => encode(fields, v, out),
        }
    }
    fn smaller(&self, v: &Value, out: &mut Vec<Value>) {
        match self {
            Self::Int(a, b) => {
                let n = v.as_i64().unwrap();
                for i in [0_i64.clamp(*a, *b), n / 2, n - n.signum()] {
                    if *a <= i && i <= *b && i.unsigned_abs() < n.unsigned_abs() {
                        out.push(json!(i));
                    }
                }
            }
            Self::Bool => {
                if v == true {
                    out.push(json!(false));
                }
            }
            Self::Record(_, fields) => candidates(fields, v, out),
            Self::List(a, b, _) => {
                let list = v.as_array().unwrap();
                if list.is_empty() {
                    return;
                }
                out.push(json!([]));
                for size in [list.len().div_ceil(2), 1] {
                    for i in (0..list.len()).step_by(size) {
                        if out.len() >= 64 {
                            break;
                        }
                        let mut next = list.clone();
                        next.drain(i..(i + size).min(list.len()));
                        out.push(Value::Array(next));
                    }
                }
                for (i, x) in list.iter().enumerate() {
                    if out.len() >= 64 {
                        break;
                    }
                    let mut smaller = Vec::new();
                    Self::Int(*a, *b).smaller(x, &mut smaller);
                    for y in smaller {
                        let mut next = list.clone();
                        next[i] = y;
                        out.push(Value::Array(next));
                    }
                }
            }
        }
    }
}
fn candidates(fields: &Inputs, v: &Value, out: &mut Vec<Value>) {
    for (name, d) in fields {
        if out.len() >= 64 {
            break;
        }
        let mut choices = Vec::new();
        d.smaller(&v[name], &mut choices);
        for x in choices {
            let mut next = v.clone();
            next[name] = x;
            out.push(next);
        }
    }
}
fn valid(inputs: &Inputs, v: &Value) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == inputs.len() && inputs.iter().all(|(n, d)| d.valid(&v[n])))
}
fn encode(inputs: &Inputs, v: &Value, out: &mut Vec<u8>) {
    for (n, d) in inputs {
        d.encode(&v[n], out);
    }
}
fn enumerate(inputs: &Inputs, mut index: usize) -> Value {
    let mut obj = json!({});
    for (name, domain) in inputs {
        let n = domain.count();
        obj[name] = domain.at(index % n);
        index /= n;
    }
    obj
}
fn sample(inputs: &Inputs, seed: &mut u64, case: usize) -> Value {
    let mut obj = json!({});
    for (n, d) in inputs {
        obj[n] = d.sample(seed, case);
    }
    obj
}

struct Runner<'a> {
    program: &'a Program,
    index: usize,
    binary: Option<&'a Path>,
    options: &'a TestOptions,
    deadline: Instant,
}
#[derive(Default)]
struct Batch {
    reached: u64,
    trace: Option<Value>,
    failure: Option<Value>,
}
impl Runner<'_> {
    fn batch(&self, values: &[Value]) -> Result<Batch> {
        let mut batch = Batch::default();
        let test = &self.program.tests[self.index];
        if let Some(binary) = self.binary {
            // One private, bounded, binary input stream per batch. No shell,
            // project paths or arbitrary JSON enter the compiled worker.
            let temp = Temp::new()?;
            let path = temp.0.join("inputs");
            let mut bytes = Vec::new();
            for v in values {
                encode(&test.inputs, v, &mut bytes);
            }
            std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
            let mut options = self.options.clone();
            options.cases = values.len();
            options.timeout_ms = self.remaining();
            let (status, info) =
                crate::worker(binary, self.index, &options, path.as_os_str(), true)?;
            if status == "TESTED" {
                batch.reached = info
                    .and_then(|v| v["reached"].as_u64())
                    .ok_or("missing structured worker evidence")?;
            } else if let Some(mut error) = info {
                error["status"] = json!(status);
                if error["has_value"] == true {
                    let i = error["value"].as_u64().ok_or("missing generated case")? as usize;
                    error["input"] = values.get(i).ok_or("invalid generated case index")?.clone();
                }
                batch.failure = Some(error);
            } else {
                return Err("missing worker failure".into());
            }
        } else {
            for v in values {
                if Instant::now() >= self.deadline {
                    batch.failure = Some(limit(test.at));
                    break;
                }
                match eval::execute_case(
                    self.program,
                    self.index,
                    None,
                    self.remaining(),
                    self.options.trace,
                    Some((v, &mut batch.reached)),
                    self.options.profile.as_ref(),
                ) {
                    Ok(events) => batch.trace = events,
                    Err(mut error) => {
                        error["input"] = v.clone();
                        batch.failure = Some(error);
                        break;
                    }
                }
            }
        }
        if let Some(error) = &mut batch.failure {
            for k in ["value", "has_value"] {
                error.as_object_mut().unwrap().remove(k);
            }
            batch.trace = error.as_object_mut().unwrap().remove("trace");
        }
        if let Some(trace) = &mut batch.trace {
            trace["input"] = batch
                .failure
                .as_ref()
                .map_or_else(|| values.last().unwrap().clone(), |e| e["input"].clone());
            trace.as_object_mut().unwrap().remove("value");
        }
        Ok(batch)
    }
    fn remaining(&self) -> u64 {
        self.deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .max(1) as u64
    }
}
fn limit(at: usize) -> Value {
    json!({"kind":"execution_limit","status":"UNKNOWN","offset":at})
}
pub fn run(
    source: &str,
    program: &Program,
    index: usize,
    options: &TestOptions,
    deadline: Instant,
    binary: Option<&Path>,
) -> Result<Value> {
    let test = &program.tests[index];
    let paths = test.paths;
    let replay = options.input.as_ref();
    if replay.is_some_and(|v| !valid(&test.inputs, v)) {
        return Err(format!(
            "--input is outside the generator domain for '{}'",
            test.name
        ));
    }
    let cases = if replay.is_some() {
        1
    } else if let Some(n) = paths {
        if options.explicit_cases {
            n.min(options.cases)
        } else {
            n
        }
    } else {
        options.cases
    };
    let runner = Runner {
        program,
        index,
        binary,
        options,
        deadline: deadline.min(Instant::now() + Duration::from_millis(options.timeout_ms)),
    };
    let mut seed = options.seed.max(1);
    let mut reached = 0_u64;
    let mut trace = None;
    let mut failure = None;
    let mut completed = 0;
    let mut attempts = 0;
    let mut shrunk = false;
    let chunk = (8192 / slots(&test.inputs)).min(1024);
    while completed < cases {
        if Instant::now() >= runner.deadline {
            failure = Some(limit(test.at));
            break;
        }
        let values: Vec<_> = (completed..cases.min(completed + chunk))
            .map(|case| {
                if let Some(v) = replay {
                    v.clone()
                } else if paths.is_some() {
                    enumerate(&test.inputs, case)
                } else {
                    sample(&test.inputs, &mut seed, case)
                }
            })
            .collect();
        let batch = runner.batch(&values)?;
        trace = batch.trace;
        if let Some(mut error) = batch.failure {
            let mut seen = std::collections::BTreeSet::new();
            if options.shrink
                && error["status"] == "FAILED"
                && replay.is_none()
                && error["input"].is_object()
            {
                'shrink: while attempts < 32 && Instant::now() < runner.deadline {
                    let mut choices = Vec::new();
                    candidates(&test.inputs, &error["input"], &mut choices);
                    for next in choices {
                        if attempts >= 32 || Instant::now() >= runner.deadline {
                            break;
                        }
                        if !seen.insert(next.to_string()) {
                            continue;
                        }
                        debug_assert!(valid(&test.inputs, &next));
                        attempts += 1;
                        let trial = runner.batch(&[next])?;
                        if let Some(smaller) = trial.failure
                            && smaller["status"] == "FAILED"
                            && smaller["kind"] == error["kind"]
                            && smaller["offset"] == error["offset"]
                            && smaller["input"].is_object()
                        {
                            error = smaller;
                            trace = trial.trace;
                            shrunk = true;
                            continue 'shrink;
                        }
                    }
                    break;
                }
            }
            failure = Some(error);
            break;
        }
        reached |= batch.reached;
        completed += values.len();
    }
    let mut report = json!({"name":test.name,"seed":options.seed,"cases":cases,"case_count_is_budget":failure.is_some()});
    if !test.fixtures.is_empty() {
        report["fixtures"] = json!(test.fixtures);
    }
    if let Some(start) = test.clock_start_ms {
        report["clock_start_ms"] = json!(start);
    }
    if let Some(total) = paths {
        let complete = completed == total && replay.is_none();
        let covered = test
            .targets
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (reached & (1 << i) != 0).then_some(n))
            .collect::<Vec<_>>();
        report["model"] = json!({"paths":total,"complete":complete,"replay":replay.is_some(),"reached":covered,"completed_batches_paths":completed});
        if failure.is_none() && replay.is_none() {
            if !complete {
                failure =
                    Some(json!({"kind":"model_case_limit","offset":test.at,"status":"UNKNOWN"}));
            } else if covered.len() != test.targets.len() {
                let missing = test
                    .targets
                    .iter()
                    .filter(|n| !covered.contains(n))
                    .collect::<Vec<_>>();
                failure = Some(
                    json!({"kind":"unreachable_target","missing":missing,"offset":test.at,"status":"FAILED"}),
                );
            }
        }
    }
    if let Some(events) = trace {
        report["trace"] = events;
    }
    report["status"] = json!("TESTED");
    if let Some(mut e) = failure {
        report["status"] = e["status"].clone();
        let loc = Diagnostic::new(source, e["offset"].as_u64().unwrap_or(0) as usize, "", "");
        e["line"] = json!(loc.line);
        e["column"] = json!(loc.column);
        e["shrink_attempts"] = json!(attempts);
        e["shrunk"] = json!(shrunk);
        if e["input"].is_object() {
            e["replay"] = json!({"test":test.name,"input":e["input"],"revision":revision(source)});
        }
        report["failure"] = e;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{checked, test_engine};
    fn run(source: &str, args: &[&str]) -> Result<Value> {
        let (p, a) = checked(source).unwrap();
        let args = ["--engine", "both"]
            .into_iter()
            .chain(args.iter().copied())
            .map(String::from)
            .collect::<Vec<_>>();
        test_engine(source, &p, &a, &args)
    }
    #[test]
    fn finite_enumeration_is_bijective_and_in_domain() {
        for n in 0..5 {
            let inputs = vec![
                ("xs".into(), Domain::List(-1, 1, n)),
                ("flag".into(), Domain::Bool),
                ("key".into(), Domain::Int(2, 3)),
            ];
            let mut values = std::collections::BTreeSet::new();
            for i in 0..count(&inputs) {
                let value = enumerate(&inputs, i);
                assert!(valid(&inputs, &value));
                assert!(values.insert(value.to_string()));
            }
            assert_eq!(
                values.len(),
                4 * (0..=n).map(|len| 3_usize.pow(len as u32)).sum::<usize>()
            );
        }
    }
    #[test]
    fn bounded_models_report_completeness_and_missing_targets() {
        let source = include_str!("../examples/model.keel");
        let full = run(source, &[]).unwrap();
        assert_eq!(full["status"], "TESTED", "{full}");
        let model = &full["tests"][1]["model"];
        assert_eq!(model["paths"], 63);
        assert_eq!(model["reached"], json!(["full", "drained"]));
        assert_eq!(model["complete"], true);
        let limit = run(source, &["--filter", "capacity two", "--cases", "60"]).unwrap();
        assert_eq!(limit["status"], "UNKNOWN");
        assert_eq!(limit["tests"][0]["failure"]["kind"], "model_case_limit");
        let missing = run(
            &source.replace("if count == 2", "if count == 3"),
            &["--filter", "capacity two"],
        )
        .unwrap();
        assert_eq!(missing["status"], "FAILED");
        assert_eq!(missing["tests"][0]["failure"]["missing"], json!(["full"]));
        let replay = run(
            source,
            &["--filter", "capacity two", "--input", r#"{"ops":[0]}"#],
        )
        .unwrap();
        assert_eq!(replay["tests"][0]["model"]["complete"], false);
        assert_eq!(replay["tests"][0]["model"]["replay"], true);
        crate::tests::stdlib_tests::sanitized_suite(source);
    }
    #[test]
    fn nested_values_shrink_and_replay_without_widening_the_domain() {
        let source = r#"
        struct Row {flag:Bool, items:List<Int>}
        property "bad" (r in gen.record(Row,gen.bool(),gen.list(min:3,max:90,length:9)), n in gen.int(min:7,max:12)) with fs {
            assert fs.read_text("file")==result.text_err("file read failed")
            test.file("file","seed")
            if Row.flag(r){assert list.len(Row.items(r)) < 2}
        }"#;
        let r = run(source, &["--trace"]).unwrap();
        assert_eq!(r["differential"]["status"], "TESTED", "{r}");
        let f = &r["tests"][0]["failure"];
        assert_eq!(f["shrunk"], true);
        assert_eq!(f["input"]["n"], 7);
        assert_eq!(f["input"]["r"]["items"].as_array().unwrap().len(), 2);
        assert_eq!(
            r["differential"]["reference"]["tests"][0]["trace"]["input"],
            f["input"]
        );
        let again = run(source, &["--input", &f["input"].to_string()]).unwrap();
        assert_eq!(again["tests"][0]["failure"]["replay"], f["replay"]);
        assert_eq!(again["tests"][0]["failure"]["shrink_attempts"], 0);
        for invalid in [
            r#"{"r":{"flag":true,"items":[2]},"n":9}"#,
            r#"{"n":10}"#,
            r#"{"r":{"flag":true,"items":[]},"n":8,"extra":true}"#,
        ] {
            assert!(run(source, &["--input", invalid]).is_err());
        }
    }
    #[test]
    fn counterexample_in_later_batch_and_unsafe_generators() {
        let r = run(
            r#"model "second" (i in gen.int(min: 1,max: 1800)) {assert i<1300}"#,
            &[],
        )
        .unwrap();
        assert_eq!(r["differential"]["status"], "TESTED", "{r}");
        assert_eq!(r["tests"][0]["failure"]["input"]["i"], 1300);
        for source in [
            r#"model "huge" (p in gen.list(min:0,max:3,length:50)){}"#,
            r#"struct A{a:Int} property "bad" (p in gen.record(A,gen.bool())){}"#,
            r#"test "bad" {test.reach("undeclared")}"#,
            r#"property "dup" (p in gen.bool(), p in gen.bool()){}"#,
            r#"property "large" (xs in gen.list(min:0,max:1,length:257)){}"#,
            r#"model "x" (p in gen.bool()) reaches("a") {test.reach("b")}"#,
        ] {
            assert!(checked(source).is_err(), "{source}");
        }
    }
}
