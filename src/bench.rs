//! Process-level measurements. No program output is echoed into the JSON stream.
use crate::{
    Analysis, Program, Result, Temp, cache, compile_source, native, numeric, option, process,
    revision,
};
use serde_json::{Value, json};
use std::{process::Command, time::Instant};

pub fn run(source: &str, program: &Program, analysis: &Analysis, args: &[String]) -> Result<Value> {
    let samples = numeric(args, "--samples", 7_usize)?;
    let timeout = numeric(args, "--timeout-ms", 5000_u64)?;
    let budget = option(args, "--max-median-us")?
        .map(|s| s.parse::<u64>().map_err(|_| "invalid --max-median-us"))
        .transpose()?;
    if !(1..=100).contains(&samples) || !(1..=60_000).contains(&timeout) {
        return Err("samples must be 1..100 and timeout-ms 1..60000".into());
    }
    if !analysis.holes.is_empty() {
        return Err("bench rejects unresolved holes".into());
    }
    let function = option(args, "--function")?;
    let pgo = args.iter().any(|s| s == "--pgo");
    let mut modules = native::modules(program, analysis, false);
    let mut iterations = 1;
    if let Some(name) = &function {
        let Some(f) = program.functions.iter().find(|f| {
            f.name == *name
                && f.public
                && f.effects.is_empty()
                && f.params.len() == 1
                && f.params[0].ty == crate::syntax::Type::Int
                && f.result == crate::syntax::Type::Int
        }) else {
            return Err("benchmark needs a public pure fn(Int) -> Int".into());
        };
        let integer = |key| {
            option(args, key)?
                .ok_or_else(|| format!("--function requires {key}"))?
                .parse::<i64>()
                .map_err(|_| format!("expected integer {key}"))
        };
        let input = native::number(integer("--input")?);
        let expected = native::number(integer("--expect")?);
        iterations = numeric(args, "--iterations", 10000_u32)?;
        if !(1..=100_000_000).contains(&iterations) {
            return Err("iterations must be 1..100000000".into());
        }
        let call = native::symbol(&f.name);
        modules.driver = format!(
            "int main(void){{k_std_init(); volatile int64_t input={input}; for(uint32_t i=0;i<{iterations};++i){{if({call}(input)!={expected}) k_fail(\"benchmark_mismatch\",{});}}return 0;}}\n",
            f.start
        );
    } else {
        if args
            .iter()
            .any(|v| matches!(v.as_str(), "--iterations" | "--input" | "--expect"))
        {
            return Err("function arguments require --function".into());
        }
        let main = program
            .functions
            .iter()
            .find(|f| f.name == "main")
            .ok_or("bench needs a main function")?;
        if main
            .effects
            .iter()
            .any(|effect| effect != "io.stdout" || pgo)
        {
            return Err(
                "bench permits only io.stdout and --pgo requires a pure entry point".into(),
            );
        }
    }
    let temp = Temp::new()?;
    let binary = temp.0.join("benchmark");
    let start = Instant::now();
    compile_source(
        &modules.single(),
        analysis,
        false,
        &binary,
        None,
        pgo.then_some(timeout),
    )?;
    let build_us = start.elapsed().as_micros();
    let mut times = Vec::new();
    let mut expected = String::new();
    for i in 0..=samples {
        let mut output = Vec::new();
        let mut cmd = Command::new(&binary);
        cmd.env_clear().current_dir(&temp.0).arg("--allow-stdout");
        let start = Instant::now();
        let result = process::capture_output(&mut cmd, timeout, 256, Some(&mut output))?;
        let elapsed = start.elapsed().as_micros();
        if result.timed_out || result.truncated || !result.status.success() {
            return Ok(
                json!({"status":if result.timed_out{"UNKNOWN"}else{"FAILED"},"sample":i,"timed_out":result.timed_out,"truncated":result.truncated,"stderr":result.stderr,"samples_us":times}),
            );
        }
        let digest = cache::digest(&output);
        if i == 0 {
            expected = digest;
            continue;
        }
        if expected != digest {
            return Err(format!("benchmark stdout changed at sample {i}"));
        }
        times.push(elapsed);
    }
    let mut sorted = times.clone();
    sorted.sort_unstable();
    let median = (sorted[(samples - 1) / 2] + sorted[samples / 2]) / 2;
    let p95 = sorted[(samples * 95).div_ceil(100) - 1];
    let slow = budget.is_some_and(|n| median > u128::from(n));
    Ok(
        json!({"schema":1,"status":if slow{"FAILED"}else{"MEASURED"},"scope":"native process including launch and output capture","function":function,"iterations_per_sample":iterations,"pgo":pgo,"native_flags":crate::native_flags()?,"revision":revision(source),"os":std::env::consts::OS,"arch":std::env::consts::ARCH,"warmups":1,"compile_us":build_us,"samples_us":times,"median_us":median,"p95_us":p95,"max_median_us":budget,"stdout_sha256":expected,"agent_efficiency":"UNKNOWN"}),
    )
}
