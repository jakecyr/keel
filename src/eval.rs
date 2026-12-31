//! Independent, bounded reference semantics. Never invokes a native backend or host effect.
#[path = "mock_host.rs"]
mod mock_host;
use crate::syntax::{DataOp, Expr, ExprKind, Mode, Program, Stmt, StmtKind, Type};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Int(i64),
    Float(f64),
    Narrow(crate::syntax::Width, i64),
    Bool(bool),
    Text(String),
    List(Vec<i64>),
    Channel(usize, bool, std::collections::VecDeque<i64>),
    Data(usize, usize, Vec<Val>),
    Option(Option<i64>),
    Result(Result<i64, String>),
    TextResult(Result<String, String>),
    Unit,
}
type Cell = Rc<RefCell<Val>>;
type Env = BTreeMap<String, Cell>;
type EResult<T> = Result<T, Fault>;
#[derive(Debug)]
struct Fault {
    kind: &'static str,
    at: usize,
    state: &'static str,
}
impl Fault {
    fn failed(kind: &'static str, at: usize) -> Self {
        Self {
            kind,
            at,
            state: "FAILED",
        }
    }
    fn limit(kind: &'static str, at: usize) -> Self {
        Self {
            kind,
            at,
            state: "UNKNOWN",
        }
    }
    fn json(&self, value: Option<i64>) -> Value {
        json!({"kind":self.kind,"offset":self.at,"has_value":value.is_some(),"value":value.unwrap_or(0),"status":self.state})
    }
}
impl Val {
    fn summary(&self) -> Value {
        match self {
            Self::Int(v) | Self::Narrow(_, v) => json!(v),
            Self::Float(v) => json!(v),
            Self::Bool(v) => json!(v),
            Self::Text(v) => json!({"redacted":true,"bytes":v.len()}),
            Self::Channel(_, _, v) => json!({"length":v.len()}),
            Self::List(v) => json!({"length":v.len()}),
            Self::Option(v) => json!(if v.is_some() { "Some" } else { "None" }),
            Self::Result(Ok(_)) | Self::TextResult(Ok(_)) => json!("Ok"),
            Self::Result(Err(_)) | Self::TextResult(Err(_)) => json!("Err"),
            Self::Data(..) | Self::Unit => Value::Null,
        }
    }
    fn from_input(domain: &crate::generate::Domain, v: &Value) -> Val {
        use crate::generate::Domain;
        match domain {
            Domain::Int(..) => Val::Int(v.as_i64().unwrap()),
            Domain::Bool => Val::Bool(v.as_bool().unwrap()),
            Domain::List(..) => Val::List(
                v.as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i.as_i64().unwrap())
                    .collect(),
            ),
            Domain::Record(id, fields) => Val::Data(
                *id,
                0,
                fields
                    .iter()
                    .map(|(n, d)| Self::from_input(d, &v[n]))
                    .collect(),
            ),
        }
    }
    fn narrow(w: crate::syntax::Width, n: i64, at: usize) -> EResult<Self> {
        let (lo, hi) = w.bounds();
        if !(lo..=hi).contains(&n) {
            return Err(Fault::failed("overflow", at));
        }
        Ok(Self::Narrow(w, n))
    }
    fn integer(&self) -> EResult<i64> {
        match self {
            Self::Int(v) | Self::Narrow(_, v) => Ok(*v),
            _ => Err(Fault::failed("reference_type_error", 0)),
        }
    }
    fn boolean(&self) -> EResult<bool> {
        match self {
            Self::Bool(v) => Ok(*v),
            _ => Err(Fault::failed("reference_type_error", 0)),
        }
    }
    fn text(&self) -> EResult<&str> {
        match self {
            Self::Text(v) => Ok(v),
            _ => Err(Fault::failed("reference_type_error", 0)),
        }
    }
    fn list(&self) -> EResult<&[i64]> {
        match self {
            Self::List(v) => Ok(v),
            _ => Err(Fault::failed("reference_type_error", 0)),
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Self::Text(v)
            | Self::Result(Err(v))
            | Self::TextResult(Ok(v))
            | Self::TextResult(Err(v)) => v.len(),
            Self::Channel(cap, _, _) => cap.saturating_mul(8),
            Self::List(v) => v.len().saturating_mul(8),
            Self::Data(_, _, members) => members.iter().fold(0usize, |n, v| {
                n.saturating_add(size_of::<Val>()).saturating_add(v.bytes())
            }),
            _ => 0,
        }
    }
}
fn cell(value: Val) -> Cell {
    Rc::new(RefCell::new(value))
}
#[derive(Default)]
struct Trace {
    events: std::collections::VecDeque<Value>,
    omitted: usize,
}
impl Trace {
    fn report(self, value: Option<i64>) -> Value {
        json!({"engine":"reference", "value":value, "events":self.events,"omitted":self.omitted,"truncated":self.omitted>0})
    }
}
#[derive(Default, serde::Serialize)]
pub struct Profile {
    cases: u64,
    steps: u64,
    owned_payload_bytes: u64,
    calls: BTreeMap<String, u64>,
}
pub type Counter = Rc<RefCell<Profile>>;
struct Evaluator<'a> {
    profile: Option<&'a Counter>,
    program: &'a Program,
    deadline: Instant,
    steps: u64,
    depth: usize,
    expression_depth: usize,
    block_depth: usize,
    allocated: usize,
    clock_ms: Option<i64>,
    host: mock_host::Host,
    trace: Option<Trace>,
    comparison: Option<Value>,
    result_type: Type,
    targets: &'a [String],
    reached: u64,
}
impl Evaluator<'_> {
    fn event(&mut self, at: usize, event: &str, detail: &str) {
        if let Some(trace) = &mut self.trace {
            if trace.events.len() == 128 {
                trace.events.pop_front();
                trace.omitted += 1;
            }
            trace.events.push_back(json!({"event":event,"detail":detail.chars().take(80).collect::<String>(),"offset":at,"depth":self.depth}));
        }
    }
    fn tick(&mut self, at: usize) -> EResult<()> {
        self.steps += 1;
        if self.steps > 1_000_000 {
            return Err(Fault::limit("reference_step_limit", at));
        }
        if Instant::now() >= self.deadline {
            return Err(Fault::limit("execution_limit", at));
        }
        Ok(())
    }
    fn account(&mut self, bytes: usize) -> EResult<()> {
        self.allocated = self.allocated.saturating_add(bytes);
        if self.allocated > 32 * 1024 * 1024 {
            return Err(Fault::limit("reference_allocation_limit", 0));
        }
        Ok(())
    }
    fn snapshot(&mut self, value: &Val) -> EResult<Val> {
        self.account(value.bytes())?;
        Ok(value.clone())
    }
    fn binding(env: &Env, name: &str, at: usize) -> EResult<Cell> {
        env.get(name)
            .cloned()
            .ok_or_else(|| Fault::failed("reference_unknown_binding", at))
    }
    fn expr(&mut self, expr: &Expr, env: &mut Env) -> EResult<Val> {
        self.evaluate(expr, env, false)
    }
    fn evaluate(&mut self, expr: &Expr, env: &mut Env, observe: bool) -> EResult<Val> {
        if self.expression_depth >= 128 {
            return Err(Fault::limit("reference_recursion_limit", expr.at));
        }
        self.expression_depth += 1;
        let result = self.expr_inner(expr, env, observe);
        self.expression_depth -= 1;
        result
    }
    fn expr_inner(&mut self, expr: &Expr, env: &mut Env, observe: bool) -> EResult<Val> {
        self.tick(expr.at)?;
        let at = expr.at;
        let result = match &expr.kind {
            ExprKind::Int(v) => Val::Int(*v),
            ExprKind::Float(v) => Val::Float(*v),
            ExprKind::Bool(v) => Val::Bool(*v),
            ExprKind::Text(v) => {
                self.account(v.len())?;
                Val::Text(v.clone())
            }
            ExprKind::Var(name) | ExprKind::Edit(name) => {
                return self.snapshot(&Self::binding(env, name, at)?.borrow());
            }
            ExprKind::Move(name) => {
                std::mem::replace(&mut *Self::binding(env, name, at)?.borrow_mut(), Val::Unit)
            }
            ExprKind::List(values) => {
                let mut list = Vec::new();
                self.account(values.len().saturating_mul(8))?;
                for value in values {
                    list.push(self.expr(value, env)?.integer()?);
                }
                Val::List(list)
            }
            ExprKind::Unary(op, value) => {
                let value = self.expr(value, env)?;
                match op.as_str() {
                    "!" => Val::Bool(!value.boolean()?),
                    "-" if matches!(value, Val::Float(_) | Val::Narrow(..)) => match value {
                        Val::Float(x) => Val::Float(-x),
                        Val::Narrow(w, n) => Val::narrow(w, -n, at)?,
                        _ => unreachable!(),
                    },
                    "-" => Val::Int(
                        value
                            .integer()?
                            .checked_neg()
                            .ok_or_else(|| Fault::failed("overflow", at))?,
                    ),
                    _ => return Err(Fault::failed("reference_operator", at)),
                }
            }
            ExprKind::Binary(op, left, right) => {
                let left = self.expr(left, env)?;
                if op == "&&" && !left.boolean()? {
                    return Ok(Val::Bool(false));
                }
                if op == "||" && left.boolean()? {
                    return Ok(Val::Bool(true));
                }
                let right = self.expr(right, env)?;
                let result = if let (Val::Float(a), Val::Float(b)) = (&left, &right) {
                    match op.as_str() {
                        "==" => Val::Bool(a == b),
                        "!=" => Val::Bool(a != b),
                        "<" => Val::Bool(a < b),
                        "<=" => Val::Bool(a <= b),
                        ">" => Val::Bool(a > b),
                        ">=" => Val::Bool(a >= b),
                        _ => {
                            if op == "/" && *b == 0.0 {
                                return Err(Fault::failed("division_by_zero", at));
                            }
                            let n = match op.as_str() {
                                "+" => a + b,
                                "-" => a - b,
                                "*" => a * b,
                                "/" => a / b,
                                _ => unreachable!(),
                            };
                            if !n.is_finite() {
                                return Err(Fault::failed("overflow", at));
                            }
                            Val::Float(n)
                        }
                    }
                } else {
                    match op.as_str() {
                        "==" => Val::Bool(left == right),
                        "!=" => Val::Bool(left != right),
                        "&&" | "||" => Val::Bool(right.boolean()?),
                        "<" => Val::Bool(left.integer()? < right.integer()?),
                        "<=" => Val::Bool(left.integer()? <= right.integer()?),
                        ">" => Val::Bool(left.integer()? > right.integer()?),
                        ">=" => Val::Bool(left.integer()? >= right.integer()?),
                        "+" | "-" | "*" | "/" | "%" => {
                            let (a, b) = (left.integer()?, right.integer()?);
                            if (op == "/" || op == "%") && b == 0 {
                                return Err(Fault::failed("division_by_zero", at));
                            }
                            let value = match op.as_str() {
                                "+" => a.checked_add(b),
                                "-" => a.checked_sub(b),
                                "*" => a.checked_mul(b),
                                "/" => a.checked_div(b),
                                _ => a.checked_rem(b),
                            };
                            let n = value.ok_or_else(|| Fault::failed("overflow", at))?;
                            if let Val::Narrow(w, _) = left {
                                Val::narrow(w, n, at)?
                            } else {
                                Val::Int(n)
                            }
                        }
                        _ => return Err(Fault::failed("reference_operator", at)),
                    }
                };
                if observe && result == Val::Bool(false) && op != "&&" && op != "||" {
                    self.comparison = Some(
                        json!({"operator":op,"actual":left.summary(),"expected":right.summary()}),
                    );
                }
                result
            }
            ExprKind::Transform {
                op,
                input,
                seed,
                item,
                body,
            } => {
                let input = self.expr(input, env)?;
                let mut acc = if let Some((_, init)) = seed {
                    self.expr(init, env)?.integer()?
                } else {
                    0
                };
                let mut locals = env.clone();
                let mut result = Vec::new();
                for &value in input.list()? {
                    locals.insert(item.clone(), cell(Val::Int(value)));
                    if let Some((name, _)) = seed {
                        locals.insert(name.clone(), cell(Val::Int(acc)));
                    }
                    let v = self.expr(body, &mut locals)?;
                    match op.as_str() {
                        "list.fold" => acc = v.integer()?,
                        "list.map" => {
                            self.account(8)?;
                            result.push(v.integer()?);
                        }
                        _ => {
                            if v.boolean()? {
                                self.account(8)?;
                                result.push(value);
                            }
                        }
                    }
                }
                if seed.is_some() {
                    Val::Int(acc)
                } else {
                    Val::List(result)
                }
            }
            ExprKind::Call(name, args) => return self.call(name, args, env, at),
        };
        Ok(result)
    }
    fn block(&mut self, body: &[Stmt], env: &mut Env) -> EResult<Option<Val>> {
        let outer: BTreeSet<_> = env.keys().cloned().collect();
        if self.block_depth >= 128 {
            return Err(Fault::limit(
                "reference_recursion_limit",
                body.first().map_or(0, |s| s.at),
            ));
        }
        self.block_depth += 1;
        let result = self.statements(body, env);
        self.block_depth -= 1;
        env.retain(|name, _| outer.contains(name));
        result
    }
    fn statements(&mut self, body: &[Stmt], env: &mut Env) -> EResult<Option<Val>> {
        for stmt in body {
            self.tick(stmt.at)?;
            let returned = match &stmt.kind {
                StmtKind::Bind {
                    name,
                    value,
                    propagate,
                    ..
                } => {
                    let mut value = self.expr(value, env)?;
                    if *propagate {
                        let (ok, payload) = match value {
                            Val::Data(_, tag, mut members) => (tag == 0, members.pop().unwrap()),
                            Val::Result(Ok(n)) => (true, Val::Int(n)),
                            Val::TextResult(Ok(s)) => (true, Val::Text(s)),
                            Val::Result(Err(s)) | Val::TextResult(Err(s)) => (false, Val::Text(s)),
                            _ => unreachable!(),
                        };
                        if !ok {
                            self.event(stmt.at, "propagate", "Err");
                            return Ok(Some(match (self.result_type, payload) {
                                (Type::Named(id), error) => Val::Data(id, 1, vec![error]),
                                (Type::ResultIntText, Val::Text(error)) => Val::Result(Err(error)),
                                (Type::ResultTextText, Val::Text(error)) => {
                                    Val::TextResult(Err(error))
                                }
                                _ => unreachable!(),
                            }));
                        }
                        value = payload;
                    }
                    env.insert(name.clone(), cell(value));
                    None
                }
                StmtKind::Assign(name, value) => {
                    let value = self.expr(value, env)?;
                    *Self::binding(env, name, stmt.at)?.borrow_mut() = value;
                    None
                }
                StmtKind::Return(value) => {
                    return Ok(Some(match value {
                        Some(v) => self.expr(v, env)?,
                        None => Val::Unit,
                    }));
                }
                StmtKind::Assert(value) => {
                    let passed = self.evaluate(value, env, true)?.boolean()?;
                    self.event(value.at, "assert", if passed { "pass" } else { "fail" });
                    if !passed {
                        return Err(Fault::failed("assertion_failure", value.at));
                    }
                    None
                }
                StmtKind::Expr(value) => {
                    self.expr(value, env)?;
                    None
                }
                StmtKind::If(condition, yes, no) => {
                    let condition = self.expr(condition, env)?.boolean()?;
                    self.event(stmt.at, "if", if condition { "then" } else { "else" });
                    self.block(if condition { yes } else { no }, env)?
                }
                StmtKind::While(condition, body) => {
                    let mut returned = None;
                    while self.expr(condition, env)?.boolean()? {
                        self.event(stmt.at, "loop", "iteration");
                        returned = self.block(body, env)?;
                        if returned.is_some() {
                            break;
                        }
                    }
                    returned
                }
                StmtKind::For(name, values, body) => {
                    let values = self.expr(values, env)?;
                    let mut returned = None;
                    for value in values.list()? {
                        env.insert(name.clone(), cell(Val::Int(*value)));
                        self.event(stmt.at, "loop", "iteration");
                        returned = self.block(body, env)?;
                        env.remove(name);
                        if returned.is_some() {
                            break;
                        }
                    }
                    returned
                }
                StmtKind::Match(value, arms) => {
                    let value = self.expr(value, env)?;
                    let (variant, payload) = match value {
                        Val::Data(id, tag, mut members) => (
                            self.program.types[id].members[tag].0.as_str(),
                            members.pop().unwrap_or(Val::Unit),
                        ),
                        Val::Option(Some(v)) => ("Some", Val::Int(v)),
                        Val::Option(None) => ("None", Val::Unit),
                        Val::TextResult(Ok(v)) => ("Ok", Val::Text(v)),
                        Val::TextResult(Err(v)) => ("Err", Val::Text(v)),
                        Val::Result(Ok(v)) => ("Ok", Val::Int(v)),
                        Val::Result(Err(v)) => ("Err", Val::Text(v)),
                        _ => return Err(Fault::failed("reference_type_error", stmt.at)),
                    };
                    self.event(stmt.at, "match", variant);
                    let arm = arms
                        .iter()
                        .find(|a| a.variant == variant)
                        .ok_or_else(|| Fault::failed("reference_nonexhaustive", stmt.at))?;
                    if let Some(name) = &arm.binding {
                        env.insert(name.clone(), cell(payload));
                    }
                    let returned = self.block(&arm.body, env)?;
                    if let Some(name) = &arm.binding {
                        env.remove(name);
                    }
                    returned
                }
            };
            if returned.is_some() {
                return Ok(returned);
            }
        }
        Ok(None)
    }
    fn standard_call(&mut self, name: &str, values: &[Val]) -> EResult<Option<Val>> {
        let value = match name {
            "result.text_ok" => Val::TextResult(Ok(values[0].text()?.into())),
            "result.text_err" => Val::TextResult(Err(values[0].text()?.into())),
            "json.parse" => Val::TextResult(crate::stdlib::json_parse(values[0].text()?)),
            "json.get" => Val::TextResult(crate::stdlib::json_get(
                values[0].text()?,
                values[1].text()?,
            )),
            "json.text" => Val::TextResult(crate::stdlib::json_text(
                values[0].text()?,
                values[1].text()?,
            )),
            "json.set" => Val::TextResult(crate::stdlib::json_set(
                values[0].text()?,
                values[1].text()?,
                values[2].text()?,
            )),
            "json.array_len" => Val::Result(crate::stdlib::json_array_len(values[0].text()?)),
            "http.path" => Val::Text(crate::stdlib::http_path(values[0].text()?)),
            "http.query" => Val::TextResult(crate::stdlib::http_query(
                values[0].text()?,
                values[1].text()?,
            )),
            "http.header" => Val::TextResult(crate::stdlib::http_header(
                values[0].text()?,
                values[1].text()?,
            )),
            "json.int" => Val::Result(
                crate::stdlib::json_get(values[0].text()?, values[1].text()?)
                    .and_then(|s| parse_integer(&s)),
            ),
            "json.quote" => {
                if values[0].text()?.len() > 1024 * 1024 {
                    return Err(Fault::limit("resource_limit", 0));
                }
                Val::Text(crate::stdlib::json_quote(values[0].text()?))
            }
            "csv.get" => Val::TextResult(crate::stdlib::csv_get(
                values[0].text()?,
                values[1].integer()?,
                values[2].integer()?,
            )),
            "sse.data" => Val::TextResult(crate::stdlib::sse_data(
                values[0].text()?,
                values[1].integer()?,
            )),
            "xml.text" => Val::TextResult(crate::stdlib::xml_text(
                values[0].text()?,
                values[1].text()?,
            )),
            "dotenv.get" => Val::TextResult(crate::stdlib::dotenv_get(
                values[0].text()?,
                values[1].text()?,
            )),
            "http.json_response" => {
                let status = values[0].integer()?;
                let body = values[1].text()?;
                Val::TextResult(if !(100..=599).contains(&status) {
                    Err("invalid HTTP status".into())
                } else {
                    crate::stdlib::json_parse(body).map(|body|format!("HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()))
                })
            }
            _ => return Ok(None),
        };
        self.account(value.bytes())?;
        Ok(Some(value))
    }
    fn call(&mut self, name: &str, args: &[Expr], env: &mut Env, at: usize) -> EResult<Val> {
        self.event(at, "call", name);
        if let Some(profile) = self.profile {
            *profile
                .borrow_mut()
                .calls
                .entry(name.to_string())
                .or_default() += 1;
        }
        if let Some(function) = self.program.functions.iter().find(|f| f.name == name) {
            if self.depth >= 64 {
                return Err(Fault::limit("reference_recursion_limit", at));
            }
            let mut locals = Env::new();
            for (arg, param) in args.iter().zip(&function.params) {
                let binding = if matches!(param.mode, Mode::Read | Mode::Edit)
                    && let ExprKind::Var(name) | ExprKind::Edit(name) = &arg.kind
                {
                    Self::binding(env, name, arg.at)?
                } else {
                    cell(self.expr(arg, env)?)
                };
                locals.insert(param.name.clone(), binding);
            }
            let outer = std::mem::replace(&mut self.result_type, function.result);
            self.depth += 1;
            let result = (|| {
                for condition in &function.requires {
                    if !self.evaluate(condition, &mut locals, true)?.boolean()? {
                        return Err(Fault::failed("precondition_failure", condition.at));
                    }
                }
                let value = self
                    .block(&function.body, &mut locals)?
                    .unwrap_or(Val::Unit);
                locals.insert("result".into(), cell(self.snapshot(&value)?));
                for condition in &function.ensures {
                    if !self.evaluate(condition, &mut locals, true)?.boolean()? {
                        return Err(Fault::failed("postcondition_failure", condition.at));
                    }
                }
                Ok(value)
            })();
            self.result_type = outer;
            self.depth -= 1;
            self.event(at, if result.is_ok() { "return" } else { "unwind" }, name);
            return result;
        }
        self.builtin_call(name, args, env, at)
    }
    fn scope(&mut self, args: &[Expr], env: &mut Env, at: usize) -> EResult<Val> {
        let Val::List(mut states) = self.expr(&args[0], env)? else {
            unreachable!()
        };
        let ExprKind::Var(worker) = &args[1].kind else {
            unreachable!()
        };
        let width = self.expr(&args[2], env)?.integer()?;
        let fuel = self.expr(&args[3], env)?.integer()?;
        let mut seed = self.expr(&args[4], env)?.integer()? as u64;
        if seed == 0 {
            seed = 1;
        }
        let ExprKind::Edit(out) = &args[5].kind else {
            unreachable!()
        };
        let output = Self::binding(env, out, at)?;
        if let Val::Channel(cap, closed, items) = &*output.borrow()
            && (*closed || states.len() > *cap - items.len())
        {
            return Ok(Val::Result(Err("channel unavailable".into())));
        }
        if !(1..=4).contains(&width) || !(0..=100000).contains(&fuel) || states.len() > 4096 {
            return Ok(Val::Result(Err("invalid task limits".into())));
        }
        let mut queue = (0..states.len()).collect::<std::collections::VecDeque<_>>();
        for i in (2..=states.len()).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            queue.swap(i - 1, (seed % i as u64) as usize);
        }
        let mut steps = 0;
        while !queue.is_empty() {
            if steps == fuel {
                self.event(at, "scope", "budget exhausted");
                return Ok(Val::Result(Err("task step budget exhausted".into())));
            }
            let count = queue.len().min(width.min(fuel - steps) as usize);
            let mut cancel = None;
            for _ in 0..count {
                let id = queue.pop_front().unwrap();
                let params = [id as i64, states[id]].map(|n| Expr {
                    kind: ExprKind::Int(n),
                    at,
                });
                let Val::Data(_, tag, mut values) = self.call(worker, &params, env, at)? else {
                    unreachable!()
                };
                if self.trace.is_some() {
                    self.event(
                        at,
                        "task",
                        &format!("{id} {}", ["Yield", "Done", "Cancel"][tag]),
                    );
                }
                let value = values.pop().unwrap();
                match tag {
                    0 => {
                        states[id] = value.integer()?;
                        queue.push_back(id);
                    }
                    1 => states[id] = value.integer()?,
                    _ => {
                        if cancel.is_none() {
                            cancel = Some(value.text()?.to_owned());
                        }
                    }
                }
            }
            steps += count as i64;
            if let Some(error) = cancel {
                return Ok(Val::Result(Err(error)));
            }
        }
        let mut target = output.borrow_mut();
        if let Val::Channel(_, _, items) = &mut *target {
            items.extend(states)
        } else {
            *target = Val::List(states);
        }
        Ok(Val::Result(Ok(steps)))
    }
    fn builtin_call(
        &mut self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
        at: usize,
    ) -> EResult<Val> {
        if name == "test.reach" {
            let ExprKind::Text(label) = &args[0].kind else {
                unreachable!()
            };
            let bit = self.targets.iter().position(|s| s == label).unwrap();
            self.reached |= 1 << bit;
            return Ok(Val::Unit);
        }
        if name == "hole" {
            return Err(Fault {
                kind: "hole_reached",
                at,
                state: "BLOCKED",
            });
        }
        if let Some(op) = self.program.data_op(name) {
            return match op {
                DataOp::Construct(id, tag, _) => {
                    self.account(args.len() * size_of::<Val>())?;
                    let members = args
                        .iter()
                        .map(|arg| self.expr(arg, env))
                        .collect::<EResult<Vec<_>>>()?;
                    Ok(Val::Data(id, tag, members))
                }
                DataOp::Field(id, index, _) => {
                    let Val::Data(actual, _, mut members) = self.expr(&args[0], env)? else {
                        unreachable!()
                    };
                    let data = &self.program.types[id];
                    let index = if data.is_trait {
                        self.program.types[actual]
                            .members
                            .iter()
                            .position(|m| *m == data.members[index])
                            .ok_or_else(|| Fault::failed("trait_projection", at))?
                    } else {
                        index
                    };
                    Ok(members.swap_remove(index))
                }
                DataOp::Clone(_) => self.expr(&args[0], env),
            };
        }
        if name == "task.scope" || name == "task.publish" {
            return self.scope(args, env, at);
        }
        if name == "parallel.map" {
            let input = self.expr(&args[0], env)?;
            let ExprKind::Var(worker) = &args[1].kind else {
                unreachable!()
            };
            if input.list()?.len() > 100000 {
                return Err(Fault::limit("resource_limit", 0));
            }
            let mut output = Vec::new();
            for value in input.list()? {
                let arg = Expr {
                    kind: ExprKind::Int(*value),
                    at,
                };
                output.push(self.call(worker, &[arg], env, at)?.integer()?);
            }
            self.account(output.len().saturating_mul(8))?;
            return Ok(Val::List(output));
        }
        if let Some(now) = self.clock_ms {
            if name == "clock.millis" {
                return Ok(Val::Int(now));
            }
            if name == "test.advance_clock" {
                let delta = self.expr(&args[0], env)?.integer()?;
                if delta < 0 {
                    return Err(Fault::failed("negative_clock_advance", at));
                }
                self.clock_ms = Some(
                    now.checked_add(delta)
                        .ok_or_else(|| Fault::failed("overflow", at))?,
                );
                return Ok(Val::Unit);
            }
        }
        if let Some(signature) = crate::check::builtin(name)
            && let Some(effect) = signature.effects.first()
        {
            let values = args
                .iter()
                .map(|arg| self.expr(arg, env))
                .collect::<EResult<Vec<_>>>()?;
            if self.host.handles(effect) {
                let value = self.host.call(name, &values, at)?;
                self.account(value.bytes())?;
                return Ok(value);
            }
            return Err(Fault {
                kind: match effect.as_str() {
                    "io.stdout" => "permission_denied_stdout",
                    "fs.read" => "permission_denied_fs",
                    "fs.write" => "permission_denied_write",
                    "process.exec" => "permission_denied_exec",
                    "clock.read" | "test.clock" => "permission_denied_clock",
                    "env.read" => "permission_denied_env",
                    _ => "permission_denied_connect",
                },
                at: 0,
                state: "BLOCKED",
            });
        }
        if name == "http.serve_app" || name == "http.serve_api" {
            let port = self.expr(&args[0], env)?.integer()?;
            self.expr(&args[1], env)?;
            if !(1..=65535).contains(&port) {
                return Err(Fault::failed("invalid_port", 0));
            }
            return Err(Fault {
                kind: "permission_denied_net",
                at: 0,
                state: "BLOCKED",
            });
        }
        if name == "http.serve" {
            if let Some(port) = args.first()
                && !(1..=65535).contains(&self.expr(port, env)?.integer()?)
            {
                return Err(Fault::failed("invalid_port", 0));
            }
            return Err(Fault {
                kind: "permission_denied_net",
                at: 0,
                state: "BLOCKED",
            });
        }
        if matches!(
            name,
            "channel.try_send" | "channel.try_receive" | "channel.close"
        ) {
            let ExprKind::Edit(n) = &args[0].kind else {
                unreachable!()
            };
            let target = Self::binding(env, n, at)?;
            let value = if args.len() == 2 {
                self.expr(&args[1], env)?.integer()?
            } else {
                0
            };
            let mut target = target.borrow_mut();
            let Val::Channel(cap, closed, items) = &mut *target else {
                unreachable!()
            };
            return Ok(match name {
                "channel.try_send" => {
                    let ok = !*closed && items.len() < *cap;
                    if ok {
                        items.push_back(value)
                    }
                    Val::Bool(ok)
                }
                "channel.close" => {
                    *closed = true;
                    Val::Unit
                }
                _ => Val::Option(items.pop_front()),
            });
        }
        if matches!(name, "list.sort" | "list.reverse") {
            let ExprKind::Edit(binding) = &args[0].kind else {
                return Err(Fault::failed("reference_edit_required", at));
            };
            let target = Self::binding(env, binding, at)?;
            let mut target = target.borrow_mut();
            let Val::List(values) = &mut *target else {
                return Err(Fault::failed("reference_type_error", at));
            };
            if name == "list.sort" {
                values.sort_unstable();
            } else {
                values.reverse();
            }
            return Ok(Val::Unit);
        }
        if name == "list.push" || name == "list.set" {
            let Some(Expr {
                kind: ExprKind::Edit(name),
                ..
            }) = args.first()
            else {
                return Err(Fault::failed("reference_edit_required", at));
            };
            let target = Self::binding(env, name, at)?;
            let a = self.expr(&args[1], env)?.integer()?;
            let b = if args.len() > 2 {
                Some(self.expr(&args[2], env)?.integer()?)
            } else {
                None
            };
            let mut target = target.borrow_mut();
            let Val::List(values) = &mut *target else {
                return Err(Fault::failed("reference_type_error", at));
            };
            if let Some(value) = b {
                let index = usize::try_from(a)
                    .ok()
                    .filter(|i| *i < values.len())
                    .ok_or_else(|| Fault::failed("bounds", at))?;
                values[index] = value;
            } else {
                self.account(8)?;
                values.push(a);
            }
            return Ok(Val::Unit);
        }
        let mut values = Vec::new();
        for arg in args {
            values.push(self.expr(arg, env)?);
        }
        if let Some(value) = self.standard_call(name, &values)? {
            return Ok(value);
        }
        let value = match name {
            "channel.new" => {
                let cap = values[0].integer()?;
                if !(1..=65536).contains(&cap) {
                    return Err(Fault::failed("channel_capacity", at));
                }
                self.account(cap as usize * 8)?;
                Val::Channel(cap as usize, false, Default::default())
            }
            "channel.len" | "channel.closed" => {
                let Val::Channel(_, closed, items) = &values[0] else {
                    unreachable!()
                };
                if name == "channel.len" {
                    Val::Int(items.len() as i64)
                } else {
                    Val::Bool(*closed)
                }
            }
            "float.from_int" => Val::Float(values[0].integer()? as f64),
            "float.to_int" => {
                let Val::Float(v) = values[0] else {
                    unreachable!()
                };
                if v < i64::MIN as f64 || v >= -(i64::MIN as f64) {
                    return Err(Fault::failed("overflow", at));
                }
                Val::Int(v as i64)
            }
            "bytes.at" | "bytes.sum" => {
                let data = values[0].text()?.as_bytes();
                let lo = values[1].integer()? as usize;
                let hi = if name == "bytes.at" {
                    lo.saturating_add(1)
                } else {
                    values[2].integer()? as usize
                };
                let view = data
                    .get(lo..hi)
                    .ok_or_else(|| Fault::failed("bounds", at))?;
                Val::Int(view.iter().map(|b| i64::from(*b)).sum())
            }
            n if n.ends_with(".from_int") && n != "text.from_int" => Val::narrow(
                crate::syntax::Width::parse(n.split_once('.').unwrap().0).unwrap(),
                values[0].integer()?,
                at,
            )?,
            n if n.ends_with(".to_int") => Val::Int(values[0].integer()?),
            "text.clone" | "list.clone" => return self.snapshot(&values[0]),
            "text.concat" => {
                let a = values[0].text()?;
                let b = values[1].text()?;
                self.account(a.len().saturating_add(b.len()))?;
                Val::Text(format!("{a}{b}"))
            }
            "text.count_byte" => {
                let needle = u8::try_from(values[1].integer()?)
                    .map_err(|_| Fault::failed("byte_range", at))?;
                Val::Int(values[0].text()?.bytes().filter(|b| *b == needle).count() as i64)
            }
            "list.count" => {
                let needle = values[1].integer()?;
                Val::Int(values[0].list()?.iter().filter(|n| **n == needle).count() as i64)
            }
            "text.len" => Val::Int(values[0].text()?.len() as i64),
            "text.from_int" => Val::Text(values[0].integer()?.to_string()),
            "text.parse_int" => Val::Result(parse_integer(values[0].text()?)),
            "list.new" => Val::List(Vec::new()),
            "list.len" => Val::Int(values[0].list()?.len() as i64),
            "list.sum" => Val::Int(
                values[0]
                    .list()?
                    .iter()
                    .try_fold(0_i64, |a, b| a.checked_add(*b))
                    .ok_or_else(|| Fault::failed("overflow", at))?,
            ),
            "list.lower_bound" => {
                let xs = values[0].list()?;
                let key = values[1].integer()?;
                let (mut lo, mut hi) = (0, xs.len());
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if xs[mid] < key {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                Val::Int(lo as i64)
            }
            "list.contains" => Val::Bool(values[0].list()?.contains(&values[1].integer()?)),
            "list.at" | "list.get" => {
                let index = values[1].integer()?;
                let result = usize::try_from(index)
                    .ok()
                    .and_then(|i| values[0].list().ok()?.get(i).copied());
                if name == "list.at" {
                    Val::Int(result.ok_or_else(|| Fault::failed("bounds", at))?)
                } else {
                    Val::Option(result)
                }
            }
            "option.some" => Val::Option(Some(values[0].integer()?)),
            "option.none" => Val::Option(None),
            "result.ok" => Val::Result(Ok(values[0].integer()?)),
            "result.err" => Val::Result(Err(values[0].text()?.into())),
            "http.response" => {
                let status = values[0].integer()?;
                let body = values[1].text()?;
                if !(100..=599).contains(&status) {
                    return Err(Fault::failed("invalid_http_status", 0));
                }
                let reason = match status {
                    200 => "OK",
                    404 => "Not Found",
                    405 => "Method Not Allowed",
                    _ => "Response",
                };
                self.account(body.len().saturating_add(256))?;
                Val::Text(format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                ))
            }
            "http.status" => {
                let text = values[0].text()?.as_bytes();
                Val::Int(
                    if text.len() >= 12
                        && text.starts_with(b"HTTP/1.1 ")
                        && text[9..12].iter().all(u8::is_ascii_digit)
                    {
                        text[9..12]
                            .iter()
                            .fold(0, |n, c| n * 10 + i64::from(c - b'0'))
                    } else {
                        0
                    },
                )
            }
            "http.body" => Val::Text(
                values[0]
                    .text()?
                    .split_once("\r\n\r\n")
                    .map_or("", |(_, body)| body)
                    .into(),
            ),
            _ => {
                return Err(Fault {
                    kind: "reference_unsupported_function",
                    at,
                    state: "BLOCKED",
                });
            }
        };
        self.account(value.bytes())?;
        Ok(value)
    }
}

fn parse_integer(text: &str) -> Result<i64, String> {
    if text.is_empty() {
        return Err("empty integer".into());
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() {
        return Err("invalid integer".into());
    }
    // Validate incrementally so an overflow before a later invalid character agrees with the language.
    let mut magnitude = 0_i128;
    let limit = if text.starts_with('-') {
        i128::from(i64::MAX) + 1
    } else {
        i128::from(i64::MAX)
    };
    for digit in digits.bytes() {
        if !digit.is_ascii_digit() {
            return Err("invalid integer".into());
        }
        magnitude = magnitude * 10 + i128::from(digit - b'0');
        if magnitude > limit {
            return Err("integer out of range".into());
        }
    }
    Ok(if text.starts_with('-') {
        -magnitude
    } else {
        magnitude
    } as i64)
}

/// Execute one already type-checked test without native compilation.
#[cfg(test)]
pub fn run_case(
    program: &Program,
    index: usize,
    value: Option<i64>,
    timeout_ms: u64,
) -> Result<(), Value> {
    execute_case(program, index, value, timeout_ms, false, None, None).map(|_| ())
}
pub(super) fn execute_case(
    program: &Program,
    index: usize,
    value: Option<i64>,
    timeout_ms: u64,
    trace: bool,
    input: Option<(&Value, &mut u64)>,
    profile: Option<&Counter>,
) -> Result<Option<Value>, Value> {
    let Some(test) = program.tests.get(index) else {
        return Err(json!({"kind":"reference_test_index","status":"FAILED","offset":0}));
    };
    let mut evaluator = Evaluator {
        profile,
        program,
        deadline: Instant::now() + Duration::from_millis(timeout_ms),
        steps: 0,
        depth: 0,
        expression_depth: 0,
        block_depth: 0,
        allocated: 0,
        clock_ms: test.clock_start_ms,
        host: mock_host::Host::new(&test.fixtures),
        trace: trace.then(Trace::default),
        comparison: None,
        result_type: Type::Unit,
        targets: &test.targets,
        reached: 0,
    };
    let mut env = Env::new();
    if let Some((name, min, max)) = &test.generator {
        let Some(value) = value.filter(|n| n >= min && n <= max) else {
            return Err(
                json!({"kind":"reference_generator_value","status":"FAILED","offset":test.at}),
            );
        };
        env.insert(name.clone(), cell(Val::Int(value)));
    }
    if let Some((v, _)) = &input {
        for (n, d) in &test.inputs {
            env.insert(n.clone(), cell(Val::from_input(d, &v[n])));
        }
    }
    let outcome = evaluator
        .block(&test.body, &mut env)
        .and_then(|_| evaluator.host.finish());
    if let Some(counters) = profile {
        let mut data = counters.borrow_mut();
        data.cases += 1;
        data.steps += evaluator.steps;
        data.owned_payload_bytes += evaluator.allocated as u64;
    }
    if let Some((_, reached)) = input {
        *reached |= evaluator.reached;
    }
    match outcome {
        Ok(()) => Ok(evaluator.trace.map(|t| t.report(value))),
        Err(e) => {
            evaluator.event(e.at, "fault", e.kind);
            let mut error = e.json(value);
            if let Some(comparison) = evaluator.comparison {
                error["comparison"] = comparison;
            }
            if let Some(t) = evaluator.trace {
                error["trace"] = t.report(value);
            }
            Err(error)
        }
    }
}

pub(super) fn generated(seed: &mut u64, index: usize, min: i64, max: i64) -> i64 {
    if index == 0 {
        return min;
    }
    if index == 1 {
        return max;
    }
    if (2..5).contains(&index) {
        let edge = [0, -1, 1][index - 2];
        if edge >= min && edge <= max {
            return edge;
        }
    }
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    let width = (i128::from(max) - i128::from(min) + 1) as u128;
    (i128::from(min) + (u128::from(*seed) % width) as i128) as i64
}

pub fn run_tests(
    source: &str,
    program: &Program,
    options: &crate::TestOptions,
) -> Result<Value, String> {
    if options.replay.is_some()
        && (program.tests.len() != 1 || program.tests[0].generator.is_none())
    {
        return Err(
            "--value replay must select exactly one property; use --filter with its full name"
                .into(),
        );
    }
    let deadline = Instant::now() + Duration::from_millis(options.budget_ms);
    let mut tests = Vec::new();
    for (index, test) in program.tests.iter().enumerate() {
        if !test.inputs.is_empty() {
            tests.push(crate::generate::run(
                source, program, index, options, deadline, None,
            )?);
            continue;
        }
        if let (Some(value), Some((_, min, max))) = (options.replay, &test.generator)
            && (value < *min || value > *max)
        {
            return Err(format!(
                "replay value {value} is outside [{min}, {max}] for '{}'",
                test.name
            ));
        }
        let cases = if test.generator.is_none() || options.replay.is_some() {
            1
        } else {
            options.cases
        };
        let worker_deadline =
            deadline.min(Instant::now() + Duration::from_millis(options.timeout_ms));
        let mut seed = options.seed.max(1);
        let mut failure = None;
        let mut trace = None;
        for case in 0..cases {
            if Instant::now() >= worker_deadline {
                failure = Some(
                    json!({"kind":"execution_limit","status":"UNKNOWN","offset":test.at,"has_value":false,"value":0}),
                );
                break;
            }
            let value = test.generator.as_ref().map(|(_, min, max)| {
                options
                    .replay
                    .unwrap_or_else(|| generated(&mut seed, case, *min, *max))
            });
            let timeout = worker_deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u64;
            match execute_case(
                program,
                index,
                value,
                timeout,
                options.trace,
                None,
                options.profile.as_ref(),
            ) {
                Ok(events) => trace = events,
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        let mut attempts = 0;
        let mut shrunk = false;
        if options.shrink
            && options.replay.is_none()
            && let Some(error) = &failure
            && error["status"] == "FAILED"
            && let Some((_, min, max)) = &test.generator
            && let Some(original) = error["value"].as_i64()
        {
            let mut best = original;
            let kind = error["kind"].clone();
            let offset = error["offset"].clone();
            let mut seen = BTreeSet::from([best]);
            while attempts < 32 && Instant::now() < deadline {
                let mut improved = false;
                for candidate in [
                    0,
                    best / 2,
                    if best > 0 {
                        best - 1
                    } else {
                        best.saturating_add(1)
                    },
                    *min,
                    *max,
                ] {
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
                    let timeout = options.timeout_ms.min(
                        deadline
                            .saturating_duration_since(Instant::now())
                            .as_millis()
                            .max(1) as u64,
                    );
                    if let Err(error) = execute_case(
                        program,
                        index,
                        Some(candidate),
                        timeout,
                        options.trace,
                        None,
                        options.profile.as_ref(),
                    ) && error["status"] == "FAILED"
                        && error["kind"] == kind
                        && error["offset"] == offset
                    {
                        failure = Some(error);
                        best = candidate;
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
        let status = failure
            .as_ref()
            .map_or("TESTED", |f| f["status"].as_str().unwrap_or("FAILED"));
        let mut result = json!({"name":test.name,"status":status,"cases":cases,"seed":options.seed,"case_count_is_budget":status!="TESTED"});
        if !test.fixtures.is_empty() {
            result["fixtures"] = json!(test.fixtures);
        }
        if let Some(start) = test.clock_start_ms {
            result["clock_start_ms"] = json!(start);
        }
        if let Some(mut failure) = failure {
            let at = failure["offset"].as_u64().unwrap_or(0) as usize;
            let location = crate::syntax::Diagnostic::new(source, at, "", "");
            failure["line"] = json!(location.line);
            failure["column"] = json!(location.column);
            failure["shrink_attempts"] = json!(attempts);
            failure["shrunk"] = json!(shrunk);
            if failure["has_value"] == true {
                failure["replay"] = json!({"test":test.name,"value":failure["value"],"revision":crate::revision(source)});
            }
            if let Some(events) = failure.as_object_mut().and_then(|f| f.remove("trace")) {
                result["trace"] = events;
            }
            result["failure"] = failure;
        } else if let Some(events) = trace {
            result["trace"] = events;
        }
        tests.push(result);
    }
    let status = if tests.is_empty() {
        "UNKNOWN"
    } else if tests.iter().any(|t| t["status"] == "FAILED") {
        "FAILED"
    } else if tests.iter().any(|t| t["status"] == "UNKNOWN") {
        "UNKNOWN"
    } else if tests.iter().any(|t| t["status"] == "BLOCKED") {
        "BLOCKED"
    } else {
        "TESTED"
    };
    Ok(
        json!({"status":status,"revision":crate::revision(source),"tests":tests,"engine":"reference","assurance":"TESTED means recorded cases only; independent evaluator, no native execution","limits":{"steps_per_case":1_000_000,"recursion":64,"cumulative_owned_payload_bytes_per_case":32*1024*1024,"heap_limit_enforced":false,"suite_ms":options.budget_ms,"worker_ms":options.timeout_ms}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options() -> crate::TestOptions {
        crate::TestOptions {
            cases: 100,
            seed: 42,
            timeout_ms: 2000,
            replay: None,
            trace: false,
            incremental: false,
            profile: None,
            input: None,
            explicit_cases: false,
            shrink: true,
            memory_mib: 256,
            budget_ms: 30000,
        }
    }
    fn evaluate(source: &str) -> Value {
        let (program, _) = crate::checked(source).unwrap();
        run_tests(source, &program, &options()).unwrap()
    }
    #[test]
    fn reference_examples_and_owned_aliases() {
        for source in [
            include_str!("../examples/web_server.keel"),
            include_str!("../examples/ownership.keel"),
            include_str!("../examples/collections.keel"),
        ] {
            assert_eq!(evaluate(source)["status"], "TESTED");
        }
        assert_eq!(
            evaluate(
                "fn replace(xs: edit List<Int>) { xs = [3] list.push(edit xs, 4) } fn forward(xs: edit List<Int>) { replace(edit xs) } test \"alias\" { var xs = [1] forward(edit xs) assert xs == [3,4] }"
            )["status"],
            "TESTED"
        );
    }
    #[test]
    fn arithmetic_contracts_holes_and_short_circuit() {
        let source = "fn positive(x: Int) -> Int requires x > 0 ensures result > 0 { return x } test \"overflow\" { let x = 9223372036854775807 + 1 } test \"division\" { let x = 1 / 0 } test \"requires\" { positive(0) } test \"hole\" { let x: Int = hole(\"x\") } test \"short circuit\" { assert true || 1 / 0 == 0 }";
        let result = evaluate(source);
        for (index, kind) in [
            "overflow",
            "division_by_zero",
            "precondition_failure",
            "hole_reached",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(result["tests"][index]["failure"]["kind"], *kind);
        }
        assert_eq!(result["tests"][3]["status"], "BLOCKED");
        assert_eq!(result["tests"][4]["status"], "TESTED");
    }
    #[test]
    fn independent_native_parity_for_examples_and_runtime_failures() {
        for source in [
            include_str!("../examples/collections.keel"),
            include_str!("../examples/counterexample.keel"),
            include_str!("../examples/holes.keel"),
            "test \"overflow\" { let x = -9223372036854775808 / -1 } test \"bounds\" { let x = list.at([1], -1) }",
        ] {
            let (program, analysis) = crate::checked(source).unwrap();
            let reference = run_tests(source, &program, &options()).unwrap();
            let native = crate::run_tests(source, &program, &analysis, &options()).unwrap();
            assert_eq!(reference["status"], native["status"]);
            for (a, b) in reference["tests"]
                .as_array()
                .unwrap()
                .iter()
                .zip(native["tests"].as_array().unwrap())
            {
                assert_eq!(a["status"], b["status"]);
                for field in ["kind", "offset", "value"] {
                    assert_eq!(
                        a["failure"][field], b["failure"][field],
                        "{field}: {a} != {b}"
                    );
                }
            }
        }
    }
    #[test]
    fn parsing_recoverable_errors_and_runtime_contracts_match_native() {
        let source = r#"
        fn bad() -> Int ensures result > 0 { return 0 }
        test "integer boundaries" {
            assert text.parse_int("-9223372036854775808") == result.ok(-9223372036854775808)
            assert text.parse_int("9223372036854775807") == result.ok(9223372036854775807)
            assert text.parse_int("9223372036854775808") == result.err("integer out of range")
            assert text.parse_int("-9223372036854775809") == result.err("integer out of range")
            assert text.parse_int("") == result.err("empty integer")
            assert text.parse_int("+") == result.err("invalid integer")
            assert text.parse_int(" 1") == result.err("invalid integer")
            assert text.parse_int("١") == result.err("invalid integer")
            assert text.parse_int("-0") == result.ok(0)
        }
        test "postcondition" { bad() }
        test "list set bounds" { var values = [1] list.set(edit values, 2, 4) }
        test "move restore loop" {
            var value = text.clone("a") var index = 0
            while index < 10 { let old = take value value = text.concat(old, "b") index = index + 1 }
            assert text.len(value) == 11
        }
        "#;
        let (program, analysis) = crate::checked(source).unwrap();
        let reference = run_tests(source, &program, &options()).unwrap();
        let native = crate::run_tests(source, &program, &analysis, &options()).unwrap();
        for (a, b) in reference["tests"]
            .as_array()
            .unwrap()
            .iter()
            .zip(native["tests"].as_array().unwrap())
        {
            assert_eq!(a["status"], b["status"], "{a} != {b}");
            assert_eq!(a["failure"]["kind"], b["failure"]["kind"]);
            assert_eq!(a["failure"]["offset"], b["failure"]["offset"]);
        }
    }

    #[test]
    fn reference_limits_and_external_effects_never_report_tested() {
        let allocated = evaluate(
            "test \"growth\" { var text = text.clone(\"a\") while true { text = text.concat(text, text) } }",
        );
        assert_eq!(allocated["status"], "UNKNOWN");
        assert_eq!(
            allocated["tests"][0]["failure"]["kind"],
            "reference_allocation_limit"
        );
        // Parsing directly exercises the evaluator's explicit host-effect rejection.
        // The normal CLI rejects an effectful test earlier during static checking.
        let program =
            crate::syntax::parse("test \"effect\" { io.println(\"never print\") }").unwrap();
        let error = run_case(&program, 0, None, 1000).unwrap_err();
        assert_eq!(error["status"], "BLOCKED");
        assert_eq!(error["kind"], "permission_denied_stdout");
    }

    #[test]
    fn bounded_loops_recursion_and_generation() {
        for source in [
            "test \"loop\" { while true {} }",
            "fn recurse() -> Int { return recurse() } test \"recursion\" { recurse() }",
        ] {
            assert_eq!(evaluate(source)["status"], "UNKNOWN");
        }
        let mut seed = 42;
        assert_eq!(generated(&mut seed, 0, i64::MIN, i64::MAX), i64::MIN);
        assert_eq!(generated(&mut seed, 1, i64::MIN, i64::MAX), i64::MAX);
        assert_eq!(
            evaluate(
                "property \"full range\" (n in gen.int(min: -9223372036854775808, max: 9223372036854775807)) { assert n >= -9223372036854775808 }"
            )["status"],
            "TESTED"
        );
    }
}
