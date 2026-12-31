use crate::check::{Analysis, builtin};
use crate::syntax::*;
use std::collections::BTreeMap;
use std::fmt::Write;

fn ctype(ty: Type) -> &'static str {
    match ty {
        Type::Int => "int64_t",
        Type::Bool => "bool",
        Type::Text => "KText",
        Type::ListInt => "KList",
        Type::OptionInt => "KOption",
        Type::ResultIntText => "KResult",
        Type::ResultTextText => "KTextResult",
        Type::Named(_) | Type::Generic(_) => "KField",
        Type::Unit => "void",
    }
}
// Generic parameters and data members share the same representation.
fn cell_type(ty: Type) -> Option<(&'static str, &'static str)> {
    Some(match ty {
        Type::Int => ("K_INT", "integer"),
        Type::Bool => ("K_BOOL", "boolean"),
        Type::Text => ("K_TEXT", "text"),
        Type::ListInt => ("K_LIST", "list"),
        Type::OptionInt => ("K_OPTION", "option"),
        Type::ResultIntText => ("K_RESULT", "result"),
        Type::ResultTextText => ("K_TEXT_RESULT", "text_result"),
        Type::Named(_) | Type::Generic(_) => return None,
        Type::Unit => unreachable!(),
    })
}
fn pack(ty: Type, value: String) -> String {
    match cell_type(ty) {
        Some((tag, field)) => format!("(KField){{.kind={tag},.as.{field}={value}}}"),
        None => value,
    }
}
fn unpack(ty: Type, value: String) -> String {
    match cell_type(ty) {
        Some((_, field)) => format!("({value}).as.{field}"),
        None => value,
    }
}
pub fn cstring(text: &str) -> String {
    let mut out = String::from("\"");
    for b in text.bytes() {
        write!(out, "\\{b:03o}").unwrap();
    }
    out.push('"');
    out
}
fn number(value: i64) -> String {
    if value == i64::MIN {
        "INT64_MIN".into()
    } else if value < 0 {
        format!("(-INT64_C({}))", -value)
    } else {
        format!("INT64_C({value})")
    }
}

// Keep expressions which could fault or have side effects on the normal,
// left-to-right path. In particular, negating INT64_MIN must still trap.
fn literal_integer(value: &Expr) -> Option<i64> {
    match &value.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Unary(op, inner) if op == "-" => literal_integer(inner)?.checked_neg(),
        _ => None,
    }
}
#[derive(Clone)]
struct Value {
    name: String,
    ty: Type,
    owned: bool,
}
struct Emitter<'a> {
    program: &'a Program,
    analysis: &'a Analysis,
    declarations: String,
    code: String,
    env: BTreeMap<String, Value>,
    drops: Vec<String>,
    temporary: Vec<String>,
    next: usize,
    tests: bool,
    comparison: Option<String>,
    result: Type,
    targets: &'a [String],
}
impl<'a> Emitter<'a> {
    fn new(program: &'a Program, analysis: &'a Analysis, tests: bool) -> Self {
        Self {
            program,
            analysis,
            declarations: String::new(),
            code: String::new(),
            env: BTreeMap::new(),
            drops: Vec::new(),
            temporary: Vec::new(),
            next: 0,
            tests,
            comparison: None,
            result: Type::Unit,
            targets: &[],
        }
    }
    fn line(&mut self, s: impl AsRef<str>) {
        writeln!(self.code, "    {}", s.as_ref()).unwrap();
    }
    fn slot(&mut self, ty: Type, temporary: bool) -> Value {
        let name = format!("v{}", self.next);
        self.next += 1;
        writeln!(self.declarations, "    {} {name} = {{0}};", ctype(ty)).unwrap();
        if ty.owned() {
            self.drops.push(name.clone());
            if temporary {
                self.temporary.push(name.clone());
            }
        }
        Value {
            name,
            ty,
            owned: ty.owned(),
        }
    }
    fn assign_temp(&mut self, ty: Type, value: String) -> Value {
        if ty == Type::Unit {
            self.line(format!("{value};"));
            return Value {
                name: String::new(),
                ty,
                owned: false,
            };
        }
        let result = self.slot(ty, true);
        self.line(format!("{} = {value};", result.name));
        result
    }
    fn transfer(v: &Value) -> String {
        if v.ty.owned() && v.owned {
            format!("k_move(&{})", v.name)
        } else {
            v.name.clone()
        }
    }
    fn drop_temps(&mut self, from: usize) {
        for name in &self.temporary[from..] {
            writeln!(self.code, "    k_drop(&{name});").unwrap();
        }
    }
    fn expr(&mut self, e: &Expr) -> Value {
        self.evaluate(e, false)
    }
    fn evaluate(&mut self, e: &Expr, observe: bool) -> Value {
        match &e.kind {
            ExprKind::Int(n) => self.assign_temp(Type::Int, number(*n)),
            ExprKind::Bool(b) => self.assign_temp(Type::Bool, b.to_string()),
            ExprKind::Text(s) => self.assign_temp(
                Type::Text,
                format!("(KText){{{}, {}, false}}", cstring(s), s.len()),
            ),
            ExprKind::List(values) => {
                // A long sequence of inlined pushes can dominate C optimization.
                // Share only the initializer. Each evaluation owns its copy.
                if !values.is_empty()
                    && let Some(items) = values
                        .iter()
                        .map(literal_integer)
                        .collect::<Option<Vec<_>>>()
                {
                    let data = format!("literal_{}", self.next);
                    writeln!(self.declarations, "    static const int64_t {data}[] = {{").unwrap();
                    for chunk in items.chunks(16) {
                        for item in chunk {
                            write!(self.declarations, "{},", number(*item)).unwrap();
                        }
                        self.declarations.push('\n');
                    }
                    self.declarations.push_str("    };\n");
                    return self.assign_temp(
                        Type::ListInt,
                        format!("k_list_copy({data}, {})", items.len()),
                    );
                }
                let list = self.assign_temp(Type::ListInt, "k_list_new()".into());
                for value in values {
                    let v = self.expr(value);
                    self.line(format!("k_list_push(&{}, {});", list.name, v.name));
                }
                list
            }
            ExprKind::Edit(name) => self.env[name].clone(),
            ExprKind::Var(name) => {
                let mut v = self.env[name].clone();
                v.owned = false;
                v
            }
            ExprKind::Move(name) => {
                let v = self.env[name].clone();
                self.assign_temp(v.ty, format!("k_move(&{})", v.name))
            }
            ExprKind::Unary(op, inner) => {
                let v = self.expr(inner);
                if op == "!" {
                    self.assign_temp(Type::Bool, format!("!{}", v.name))
                } else {
                    self.assign_temp(Type::Int, format!("k_sub(0,{}, {})", v.name, e.at))
                }
            }
            ExprKind::Binary(op, left, right) => {
                let a = self.expr(left);
                if op == "&&" || op == "||" {
                    let result = self.slot(Type::Bool, false);
                    self.line(format!("{} = {};", result.name, a.name));
                    self.line(format!(
                        "if ({}{}) {{",
                        if op == "||" { "!" } else { "" },
                        result.name
                    ));
                    let b = self.expr(right);
                    self.line(format!("{} = {};", result.name, b.name));
                    self.line("}");
                    return result;
                }
                let b = self.expr(right);
                if observe && matches!(op.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=") {
                    if cell_type(a.ty).is_none() {
                        self.comparison = Some(format!(
                            r#""{op}",k_field_format({}),k_field_summary({}),k_field_summary({})"#,
                            a.name, a.name, b.name
                        ));
                    } else {
                        let (kind, field) = match a.ty {
                            Type::Int => (0, ""),
                            Type::Bool => (1, ""),
                            Type::Text => (2, ".len"),
                            Type::ListInt => (3, ".len"),
                            Type::OptionInt => (4, ".some"),
                            Type::ResultIntText | Type::ResultTextText => (5, ".ok"),
                            _ => unreachable!(),
                        };
                        self.comparison = Some(format!(
                            r#""{op}",{kind},{}{field},{}{field}"#,
                            a.name, b.name
                        ));
                    }
                }
                if matches!(
                    a.ty,
                    Type::Named(_)
                        | Type::Generic(_)
                        | Type::Text
                        | Type::ListInt
                        | Type::OptionInt
                        | Type::ResultIntText
                        | Type::ResultTextText
                ) {
                    let equal = match a.ty {
                        Type::Generic(_) | Type::Named(_) => "k_field_equal",
                        Type::Text => "k_equal",
                        Type::ListInt => "k_list_equal",
                        Type::OptionInt => "k_option_equal",
                        Type::ResultIntText => "k_result_equal",
                        Type::ResultTextText => "k_text_result_equal",
                        _ => unreachable!(),
                    };
                    return self.assign_temp(
                        Type::Bool,
                        format!(
                            "{}{equal}({}, {})",
                            if op == "!=" { "!" } else { "" },
                            a.name,
                            b.name
                        ),
                    );
                }
                if let Some(fun) = match op.as_str() {
                    "+" => Some("k_add"),
                    "-" => Some("k_sub"),
                    "*" => Some("k_mul"),
                    "/" => Some("k_div"),
                    "%" => Some("k_rem"),
                    _ => None,
                } {
                    self.assign_temp(
                        Type::Int,
                        format!("{fun}({}, {}, {})", a.name, b.name, e.at),
                    )
                } else {
                    self.assign_temp(Type::Bool, format!("{} {op} {}", a.name, b.name))
                }
            }
            ExprKind::Call(name, args) if name == "hole" => {
                let ty = self
                    .analysis
                    .holes
                    .iter()
                    .find(|h| h.offset == e.at)
                    .unwrap()
                    .expected;
                self.line(format!("k_fail(\"hole_reached\",{});", e.at));
                if ty == Type::Unit {
                    Value {
                        name: String::new(),
                        ty,
                        owned: false,
                    }
                } else {
                    self.slot(ty, true)
                }
            }
            ExprKind::Call(name, args) if name == "test.reach" => {
                let ExprKind::Text(label) = &args[0].kind else {
                    unreachable!()
                };
                let bit = self.targets.iter().position(|s| s == label).unwrap();
                self.assign_temp(Type::Unit, format!("k_reached |= UINT64_C(1) << {bit}"))
            }
            ExprKind::Call(name, args) if name == "task.scope" => {
                let input = self.expr(&args[0]);
                let ExprKind::Var(worker) = &args[1].kind else {
                    unreachable!()
                };
                let width = self.expr(&args[2]);
                let fuel = self.expr(&args[3]);
                let seed = self.expr(&args[4]);
                let output = self.expr(&args[5]);
                self.assign_temp(
                    Type::ResultIntText,
                    format!(
                        "k_task_scope({},{},{},{},{},&{},{})",
                        input.name,
                        symbol(worker),
                        width.name,
                        fuel.name,
                        seed.name,
                        output.name,
                        self.tests
                    ),
                )
            }
            ExprKind::Call(name, args) if name == "parallel.map" => {
                let values = self.expr(&args[0]);
                let ExprKind::Var(handler) = &args[1].kind else {
                    unreachable!()
                };
                self.assign_temp(
                    Type::ListInt,
                    format!("k_parallel_map({}, {})", values.name, symbol(handler)),
                )
            }
            ExprKind::Call(name, args) if name == "http.serve_app" || name == "http.serve_api" => {
                let port = self.expr(&args[0]);
                let root = self.expr(&args[1]);
                let ExprKind::Var(handler) = &args[2].kind else {
                    unreachable!()
                };
                self.assign_temp(
                    Type::Unit,
                    format!(
                        "{}({}, {}, {})",
                        if name == "http.serve_api" {
                            "k_serve_api"
                        } else {
                            "k_serve_app"
                        },
                        port.name,
                        root.name,
                        symbol(handler)
                    ),
                )
            }
            ExprKind::Call(name, args) if name == "http.serve" => {
                let port = self.expr(&args[0]);
                let ExprKind::Var(handler) = &args[1].kind else {
                    unreachable!()
                };
                self.assign_temp(
                    Type::Unit,
                    format!("k_serve({}, {})", port.name, symbol(handler)),
                )
            }
            ExprKind::Call(name, args) => {
                if let Some(op) = self.program.data_op(name) {
                    return self.data_expr(op, args);
                }
                let (params, result, target) = if let Some(b) = builtin(name) {
                    let target = match name.as_str() {
                        "result.text_ok" => "k_text_ok",
                        "result.text_err" => "k_text_err",
                        "dotenv.get" => "k_dotenv_get",
                        "json.parse" => "k_json_parse",
                        "json.get" => "k_json_get",
                        "json.set" => "k_json_set",
                        "json.array_len" => "k_json_array_len",
                        "http.path" => "k_http_path",
                        "http.query" => "k_http_query",
                        "http.header" => "k_http_header",
                        "json.text" => "k_json_text",
                        "json.int" => "k_json_int",
                        "json.quote" => "k_json_quote",
                        "csv.get" => "k_csv_get",
                        "xml.text" => "k_xml_text",
                        "sse.data" => "k_sse_data",
                        "fs.read_text" => "k_read_text",
                        "fs.write_text" => "k_write_text",
                        "process.run" => "k_process_run",
                        "process.run_timeout" => "k_process_run_timeout",
                        "process.spawn" => "k_process_spawn",
                        "process.poll" => "k_process_poll",
                        "process.terminate" => "k_process_terminate",
                        "test.file" => "k_mock_file",
                        "test.deny_write" => "k_mock_deny_write",
                        "test.set_env" => "k_mock_set_env",
                        "test.stdout" => "k_mock_stdout",
                        "test.reply" => "k_mock_reply",
                        "test.post_reply" => "k_mock_post_reply",
                        "test.advance_clock" => "k_test_advance_clock",
                        "clock.millis" => "k_clock_millis",
                        "env.get" => "k_env_get",
                        "http.get" => "k_http_get",
                        "http.post_json" => "k_http_post_json",
                        "http.post_json_timeout" => "k_http_post_json_timeout",
                        "http.json_response" => "k_json_response",
                        "tcp.exchange" => "k_tcp_exchange",
                        "udp.exchange" => "k_udp_exchange",
                        "websocket.exchange" => "k_websocket_exchange",
                        "text.clone" => "k_clone",
                        "text.concat" => "k_concat",
                        "text.count_byte" => "k_count_byte",
                        "list.count" => "k_list_count",
                        "text.len" => "k_len",
                        "text.from_int" => "k_from_int",
                        "text.parse_int" => "k_parse_int",
                        "list.new" => "k_list_new",
                        "list.clone" => "k_list_clone",
                        "list.len" => "k_list_len",
                        "list.get" => "k_list_get",
                        "list.at" => "k_list_at",
                        "list.sort" => "k_list_sort",
                        "list.reverse" => "k_list_reverse",
                        "list.lower_bound" => "k_list_lower_bound",
                        "list.sum" => "k_list_sum",
                        "list.contains" => "k_list_contains",
                        "list.push" => "k_list_push",
                        "list.set" => "k_list_set",
                        "option.some" => "k_some",
                        "option.none" => "k_none",
                        "result.ok" => "k_ok",
                        "result.err" => "k_err",
                        "io.println" => "k_println",
                        "http.response" => "k_response",
                        "http.status" => "k_status",
                        "http.body" => "k_body",
                        _ => unreachable!(),
                    };
                    // A test binary never forwards fixture calls to real adapters,
                    // including calls inside ordinary application functions.
                    let target = if self.tests
                        && b.effects.iter().any(|effect| {
                            matches!(
                                effect.as_str(),
                                "fs.read" | "fs.write" | "io.stdout" | "env.read" | "net.connect"
                            )
                        }) {
                        target.replacen("k_", "k_mock_", 1)
                    } else {
                        target.to_owned()
                    };
                    (b.params, b.result, target)
                } else {
                    let f = self
                        .program
                        .functions
                        .iter()
                        .find(|f| f.name == *name)
                        .unwrap();
                    (
                        f.params.iter().map(|p| (p.ty, p.mode)).collect(),
                        f.result,
                        symbol(name),
                    )
                };
                let mut values = Vec::new();
                let mut inferred = BTreeMap::new();
                for (arg, (ty, mode)) in args.iter().zip(&params) {
                    let mode = *mode;
                    let v = self.expr(arg);
                    if let Type::Generic(id) = ty {
                        inferred.insert(*id, v.ty);
                    }
                    // Materialize transfers before evaluating the next argument: C argument order is unspecified.
                    if mode == Mode::Take {
                        let passed = self.slot(v.ty, true);
                        self.line(format!("{} = {};", passed.name, Self::transfer(&v)));
                        values.push((passed, mode));
                    } else {
                        values.push((v, mode));
                    }
                }
                let mut arguments = values
                    .iter()
                    .zip(params)
                    .map(|((v, t), (ty, _))| {
                        let value = if *t == Mode::Take {
                            Self::transfer(v)
                        } else if *t == Mode::Edit {
                            format!("&{}", v.name)
                        } else {
                            v.name.clone()
                        };
                        if matches!(ty, Type::Generic(_)) {
                            pack(v.ty, value)
                        } else {
                            value
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                if target.starts_with("k_mock_")
                    || matches!(
                        name.as_str(),
                        "list.at"
                            | "list.set"
                            | "list.sum"
                            | "test.advance_clock"
                            | "text.count_byte"
                    )
                {
                    if !arguments.is_empty() {
                        arguments.push_str(", ");
                    }
                    write!(arguments, "{}", e.at).unwrap();
                }
                let call = format!("{target}({arguments})");
                if let Type::Generic(id) = result {
                    let ty = inferred[&id];
                    self.assign_temp(ty, unpack(ty, call))
                } else {
                    self.assign_temp(result, call)
                }
            }
        }
    }
    fn input(&mut self, domain: &crate::generate::Domain) -> Value {
        use crate::generate::Domain;
        match domain {
            Domain::Int(..) | Domain::Bool => {
                self.assign_temp(domain.ty(), "k_next_input()".into())
            }
            Domain::List(_, _, max) => {
                self.assign_temp(Type::ListInt, format!("k_list_input({max})"))
            }
            Domain::Record(id, fields) => {
                let v = self.assign_temp(Type::Named(*id), format!("k_data(0,{})", fields.len()));
                for (i, (_, field)) in fields.iter().enumerate() {
                    let child = self.input(field);
                    self.line(format!(
                        "{}.as.data->fields[{i}] = {};",
                        v.name,
                        pack(child.ty, Self::transfer(&child))
                    ));
                }
                v
            }
        }
    }
    fn data_expr(&mut self, op: DataOp, args: &[Expr]) -> Value {
        match op {
            DataOp::Construct(id, tag, _) => {
                let out =
                    self.assign_temp(Type::Named(id), format!("k_data({tag},{})", args.len()));
                for (i, arg) in args.iter().enumerate() {
                    let v = self.expr(arg);
                    self.line(format!(
                        "{}.as.data->fields[{i}] = {};",
                        out.name,
                        pack(v.ty, Self::transfer(&v))
                    ));
                }
                out
            }
            DataOp::Field(_, index, ty) => {
                let data = self.expr(&args[0]);
                let cell = format!("{}.as.data->fields[{index}]", data.name);
                let copy = if ty.owned() {
                    format!("k_field_clone({cell})")
                } else {
                    cell
                };
                self.assign_temp(ty, unpack(ty, copy))
            }
            DataOp::Clone(id) => {
                let value = self.expr(&args[0]);
                self.assign_temp(Type::Named(id), format!("k_field_clone({})", value.name))
            }
        }
    }
    // Move the selected payload out of an owned result. Both paths still
    // pass through the ordinary postcondition and cleanup epilogue.
    fn propagate(&mut self, v: Value) -> Value {
        let (ok, err) = self.program.result_parts(v.ty).unwrap();
        let (failed, error, success) = if matches!(v.ty, Type::Named(_)) {
            let cell = format!("k_field_move(&{}.as.data->fields[0])", v.name);
            (
                format!("{}.as.data->tag == 1", v.name),
                unpack(err, cell.clone()),
                unpack(ok, cell),
            )
        } else {
            (
                format!("!{}.ok", v.name),
                format!("k_move(&{}.error)", v.name),
                if ok.owned() {
                    format!("k_move(&{}.value)", v.name)
                } else {
                    format!("{}.value", v.name)
                },
            )
        };
        self.line(format!("if ({failed}) {{"));
        match self.result {
            Type::Named(_) => self.line(format!(
                "k_result=k_data(1,1); k_result.as.data->fields[0]={};",
                pack(err, error)
            )),
            Type::ResultIntText => self.line(format!("k_result=k_err({error});")),
            Type::ResultTextText => self.line(format!("k_result=k_text_err({error});")),
            _ => unreachable!(),
        }
        self.line("goto k_cleanup; }");
        self.assign_temp(ok, success)
    }
    fn assertion(&mut self, e: &Expr, kind: &str) {
        let begin = self.temporary.len();
        let v = self.evaluate(e, self.tests);
        if let Some(operands) = self.comparison.take() {
            self.line(format!(
                r#"if (!{}) k_comparison_failure("{kind}",{},{operands});"#,
                v.name, e.at
            ));
        } else {
            self.line(format!(r#"if (!{}) k_fail("{kind}",{});"#, v.name, e.at));
        }
        self.drop_temps(begin);
    }
    fn block(&mut self, body: &[Stmt]) {
        let outer = self.env.clone();
        let mut locals = Vec::new();
        for stmt in body {
            let begin = self.temporary.len();
            match &stmt.kind {
                StmtKind::Bind {
                    name,
                    value,
                    propagate,
                    ..
                } => {
                    let v = self.expr(value);
                    let v = if *propagate { self.propagate(v) } else { v };
                    let local = self.slot(v.ty, false);
                    self.line(format!("{} = {};", local.name, Self::transfer(&v)));
                    if local.ty.owned() {
                        locals.push(local.name.clone());
                    }
                    self.env.insert(name.clone(), local);
                }
                StmtKind::Assign(name, value) => {
                    let v = self.expr(value);
                    let local = self.env[name].clone();
                    if local.ty.owned() {
                        self.line(format!("k_drop(&{});", local.name));
                    }
                    self.line(format!("{} = {};", local.name, Self::transfer(&v)));
                }
                StmtKind::Return(value) => {
                    if let Some(e) = value {
                        let mut v = self.expr(e);
                        if let ExprKind::Var(name) = &e.kind {
                            v = self.env[name].clone();
                        }
                        if v.ty != Type::Unit {
                            self.line(format!("k_result = {};", Self::transfer(&v)));
                        }
                    }
                    self.line("goto k_cleanup;");
                }
                StmtKind::Assert(e) => self.assertion(e, "assertion_failure"),
                StmtKind::Expr(e) => {
                    self.expr(e);
                }
                StmtKind::If(condition, yes, no) => {
                    let v = self.expr(condition);
                    self.drop_temps(begin);
                    self.line(format!("if ({}) {{", v.name));
                    self.block(yes);
                    self.line("} else {");
                    self.block(no);
                    self.line("}");
                }
                StmtKind::While(condition, body) => {
                    self.line("while (true) {");
                    let v = self.expr(condition);
                    self.drop_temps(begin);
                    self.line(format!("if (!{}) break;", v.name));
                    self.block(body);
                    self.line("}");
                }
                StmtKind::For(name, values, body) => {
                    let list = self.expr(values);
                    let index = self.slot(Type::Int, false);
                    let item = self.slot(Type::Int, false);
                    self.line(format!(
                        "for ({} = 0; {} < k_list_len({}); {}++) {{",
                        index.name, index.name, list.name, index.name
                    ));
                    self.line(format!(
                        "{} = k_list_at({}, {}, {});",
                        item.name, list.name, index.name, stmt.at
                    ));
                    self.env.insert(name.clone(), item);
                    self.block(body);
                    self.env.remove(name);
                    self.line("}");
                }
                StmtKind::Match(value, arms) => {
                    let v = self.expr(value);
                    for (i, arm) in arms.iter().enumerate() {
                        if let Type::Named(id) = v.ty {
                            let (tag, (_, ty)) = self.program.types[id]
                                .members
                                .iter()
                                .enumerate()
                                .find(|(_, m)| m.0 == arm.variant)
                                .unwrap();
                            self.line(format!(
                                "{}if ({}.as.data->tag == {tag}) {{",
                                if i == 0 { "" } else { "else " },
                                v.name
                            ));
                            if let Some(binding) = &arm.binding {
                                self.env.insert(
                                    binding.clone(),
                                    Value {
                                        ty: *ty,
                                        owned: false,
                                        name: unpack(*ty, format!("{}.as.data->fields[0]", v.name)),
                                    },
                                );
                            }
                            self.block(&arm.body);
                            if let Some(binding) = &arm.binding {
                                self.env.remove(binding);
                            }
                            self.line("}");
                            continue;
                        }
                        let positive = matches!(arm.variant.as_str(), "Some" | "Ok");
                        let field = if v.ty == Type::OptionInt {
                            "some"
                        } else {
                            "ok"
                        };
                        self.line(format!(
                            "{}if ({}{}.{} ) {{",
                            if i == 0 { "" } else { "else " },
                            if positive { "" } else { "!" },
                            v.name,
                            field
                        ));
                        if let Some(binding) = &arm.binding {
                            self.env.insert(
                                binding.clone(),
                                Value {
                                    name: format!(
                                        "{}.{}",
                                        v.name,
                                        if arm.variant == "Err" {
                                            "error"
                                        } else {
                                            "value"
                                        }
                                    ),
                                    ty: if arm.variant == "Err" || v.ty == Type::ResultTextText {
                                        Type::Text
                                    } else {
                                        Type::Int
                                    },
                                    owned: false,
                                },
                            );
                        }
                        self.block(&arm.body);
                        if let Some(binding) = &arm.binding {
                            self.env.remove(binding);
                        }
                        self.line("}");
                    }
                }
            }
            self.drop_temps(begin);
        }
        for local in locals {
            self.line(format!("k_drop(&{local});"));
        }
        self.env = outer;
    }
    fn finish(mut self, signature: &str, result: Type, ensures: &[Expr]) -> String {
        self.line("k_cleanup:;");
        if result != Type::Unit {
            self.env.insert(
                "result".into(),
                Value {
                    name: "k_result".into(),
                    ty: result,
                    owned: false,
                },
            );
        }
        for e in ensures {
            self.assertion(e, "postcondition_failure");
        }
        for name in self.drops.clone() {
            self.line(format!("k_drop(&{name});"));
        }
        if result == Type::Unit {
            self.line("return;");
        } else {
            self.line("return k_result;");
        }
        format!(
            "{signature} {{\n{}{}{}\n}}\n",
            if result != Type::Unit {
                format!("    {} k_result = {{0}};\n", ctype(result))
            } else {
                String::new()
            },
            self.declarations,
            self.code
        )
    }
}
fn symbol(name: &str) -> String {
    match name.split_once('.') {
        Some((namespace, local)) => format!("kp_{}_{namespace}_{local}", namespace.len()),
        None => format!("f_{name}"),
    }
}
fn signature(f: &Function) -> String {
    format!(
        "K_LINK {} {}({})",
        ctype(f.result),
        symbol(&f.name),
        if f.params.is_empty() {
            "void".into()
        } else {
            f.params
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    format!(
                        "{} {}p{i}",
                        ctype(p.ty),
                        if p.mode == Mode::Edit { "*" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        }
    )
}
pub fn emit(program: &Program, analysis: &Analysis, tests: bool) -> String {
    modules(program, analysis, tests).single()
}
pub struct Modules {
    pub header: String,
    pub functions: Vec<String>,
    pub driver: String,
}
impl Modules {
    pub fn profile(mut self, program: &Program) -> Self {
        let names = program
            .functions
            .iter()
            .map(|f| cstring(&f.name))
            .collect::<Vec<_>>()
            .join(",");
        let runtime = format!(
            "#define KEEL_FUNCTION_COUNT {}\n#define KEEL_FUNCTION_NAMES {{{names}}}\n{}",
            program.functions.len(),
            include_str!("profile.c")
        );
        self.header = self.header.replacen("/* KEEL_COUNTERS */", &runtime, 1);
        self
    }
    pub fn single(&self) -> String {
        let mut source = self.header.clone();
        for unit in &self.functions {
            source.push_str(unit);
        }
        source.push_str(&self.driver);
        source
    }
}
pub fn modules(program: &Program, analysis: &Analysis, tests: bool) -> Modules {
    let mut out = include_str!("runtime.c").to_string();
    if !program.types.is_empty() || program.functions.iter().any(|f| !f.generics.is_empty()) {
        out.push_str(include_str!("data.c"));
    }
    if uses_builtin(analysis, "text.count_byte") || uses_builtin(analysis, "list.count") {
        out.push_str(include_str!("simd.c"));
    }
    out.push_str(include_str!("stdlib.c"));
    if uses_builtin(analysis, "task.scope") {
        out.push_str(include_str!("tasks.c"));
    }
    let simulated_clock = tests
        && program
            .tests
            .iter()
            .any(|test| test.clock_start_ms.is_some());
    if simulated_clock {
        out.push_str("\n#define KEEL_TEST_CLOCK 1\n");
    }
    out.push_str(include_str!("process_runtime.c"));
    out.push_str(include_str!("http_app.c"));
    if tests {
        out.push_str(include_str!("mock_host.c"));
        if program.tests.iter().any(|t| !t.inputs.is_empty()) {
            out.push_str(include_str!("test_input.c"));
        }
    } else if uses_builtin(analysis, "http.get")
        || uses_builtin(analysis, "http.post_json")
        || uses_builtin(analysis, "http.post_json_timeout")
        || uses_builtin(analysis, "websocket.exchange")
    {
        out.insert_str(0, "#define KEEL_CURL 1\n");
    }
    if uses_builtin(analysis, "xml.text") {
        out.insert_str(0, "#define KEEL_XML 1\n");
    }
    for f in &program.functions {
        writeln!(out, "{};", signature(f)).unwrap();
    }
    if tests {
        for i in 0..program.tests.len() {
            writeln!(out, "K_LINK void test_{i}(void);").unwrap();
        }
    }
    let header = out;
    let mut functions = Vec::new();
    let mut out = String::new();
    for (index, f) in program.functions.iter().enumerate() {
        let mut e = Emitter::new(program, analysis, tests);
        e.line(format!("K_HIT({index});"));
        e.result = f.result;
        for (i, p) in f.params.iter().enumerate() {
            let name = if p.mode == Mode::Edit {
                format!("(*p{i})")
            } else {
                format!("p{i}")
            };
            if p.ty.owned() && p.mode == Mode::Take {
                e.drops.push(name.clone());
            }
            e.env.insert(
                p.name.clone(),
                Value {
                    name,
                    ty: p.ty,
                    owned: p.mode == Mode::Take,
                },
            );
        }
        for contract in &f.requires {
            e.assertion(contract, "precondition_failure");
        }
        e.block(&f.body);
        functions.push(e.finish(&signature(f), f.result, &f.ensures));
    }
    if tests {
        for (i, test) in program.tests.iter().enumerate() {
            let mut e = Emitter::new(program, analysis, tests);
            e.targets = &test.targets;
            for (n, d) in &test.inputs {
                let input = e.input(d);
                e.env.insert(n.clone(), input);
            }
            if let Some((name, _, _)) = &test.generator {
                e.env.insert(
                    name.clone(),
                    Value {
                        name: "k_case_value".into(),
                        ty: Type::Int,
                        owned: false,
                    },
                );
            }
            // The worker calls this function anew for every property case.
            if simulated_clock {
                e.line(format!(
                    "k_test_clock_ms = {};",
                    number(test.clock_start_ms.unwrap_or(-1))
                ));
            }
            if !test.fixtures.is_empty() {
                let flags = [Fixture::Fs, Fixture::Env, Fixture::Net, Fixture::Stdout]
                    .map(|fixture| test.fixtures.contains(&fixture).to_string());
                e.line(format!("k_mock_begin({});", flags.join(", ")));
            }
            e.block(&test.body);
            if !test.fixtures.is_empty() {
                e.line("k_mock_finish();");
            }
            functions.push(e.finish(&format!("K_LINK void test_{i}(void)"), Type::Unit, &[]));
        }
        out.push_str("int main(int argc, char **argv) {\n k_std_init();\n if(argc!=5) return 64;\n size_t selected=(size_t)strtoull(argv[1],NULL,10);\n uint64_t seed=strtoull(argv[2],NULL,10); if(!seed) seed=1;\n size_t cases=(size_t)strtoull(argv[3],NULL,10);\n switch(selected) {\n");
        for (i, test) in program.tests.iter().enumerate() {
            writeln!(out, "case {i}:").unwrap();
            if !test.inputs.is_empty() {
                writeln!(out, "k_input_batch(argv[4],cases,test_{i}); break;").unwrap();
            } else if let Some((_, min, max)) = &test.generator {
                writeln!(out,"k_has_value=true; if(strcmp(argv[4],\"auto\")) {{ k_case_value=strtoll(argv[4],NULL,10); test_{i}(); }} else {{ for(size_t i=0;i<cases;i++) {{ k_case_value=k_generate(&seed,i,{},{}); test_{i}(); }} }} break;",number(*min),number(*max)).unwrap();
            } else {
                writeln!(out, "test_{i}(); break;").unwrap();
            }
        }
        out.push_str("default: return 64;\n } return 0;\n}\n");
    } else {
        out.push_str("int main(int argc, char **argv) {\n K_PROFILE_START(); k_std_init();\n for(int i=1;i<argc;i++) { if(!strncmp(argv[i],\"--allow-net=\",12)) k_net_permission=argv[i]+12; else if(!strcmp(argv[i],\"--allow-stdout\")) k_stdout_permission=true; else if(k_std_permission(argv[i])) {} else { fprintf(stderr,\"unknown runtime option: %s\\n\",argv[i]); return 64; } }\n");
        if program.functions.iter().any(|f| f.name == "main") {
            out.push_str("f_main(); return 0;\n}\n");
        } else {
            out.push_str("return 0;\n}\n");
        }
    }
    Modules {
        header,
        functions,
        driver: out,
    }
}

// Search the checked call graph, including test bodies recorded by the checker.
pub fn uses_builtin(analysis: &Analysis, name: &str) -> bool {
    analysis.calls.values().any(|calls| calls.contains(name))
}
