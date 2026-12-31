use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub kind: String,
    pub message: String,
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}
impl Diagnostic {
    pub fn new(source: &str, offset: usize, kind: &str, message: impl Into<String>) -> Self {
        let prefix = &source[..offset.min(source.len())];
        Self {
            kind: kind.into(),
            message: message.into(),
            offset,
            line: prefix.bytes().filter(|b| *b == b'\n').count() + 1,
            column: prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1,
        }
    }
}
pub type DResult<T> = Result<T, Diagnostic>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Width {
    I8,
    I16,
    I32,
    U8,
    U16,
    U32,
}
impl Width {
    pub fn bounds(self) -> (i64, i64) {
        match self {
            Self::I8 => (i8::MIN.into(), i8::MAX.into()),
            Self::I16 => (i16::MIN.into(), i16::MAX.into()),
            Self::I32 => (i32::MIN.into(), i32::MAX.into()),
            Self::U8 => (0, u8::MAX.into()),
            Self::U16 => (0, u16::MAX.into()),
            Self::U32 => (0, u32::MAX.into()),
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "I8" => Self::I8,
            "I16" => Self::I16,
            "I32" => Self::I32,
            "U8" => Self::U8,
            "U16" => Self::U16,
            "U32" => Self::U32,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Type {
    Float,
    Narrow(Width),
    Int,
    Bool,
    Text,
    ListInt,
    ChannelInt,
    OptionInt,
    ResultIntText,
    ResultTextText,
    Named(usize),
    Generic(usize),
    Unit,
}
impl Type {
    pub fn owned(self) -> bool {
        matches!(
            self,
            Self::Named(_)
                | Self::Generic(_)
                | Self::Text
                | Self::ListInt
                | Self::ChannelInt
                | Self::ResultIntText
                | Self::ResultTextText
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Mode {
    Worker,
    Value,
    Read,
    Take,
    Edit,
}
#[derive(Clone, Debug, Serialize)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    pub mode: Mode,
}
#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub at: usize,
}
#[derive(Clone, Debug)]
pub enum ExprKind {
    Float(f64),
    Int(i64),
    Bool(bool),
    Text(String),
    Var(String),
    Move(String),
    Edit(String),
    List(Vec<Expr>),
    Transform {
        op: String,
        input: Box<Expr>,
        seed: Option<(String, Box<Expr>)>,
        item: String,
        body: Box<Expr>,
    },
    Call(String, Vec<Expr>),
    Unary(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
}
#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub at: usize,
}
#[derive(Clone, Debug)]
pub enum StmtKind {
    Bind {
        propagate: bool,
        mutable: bool,
        name: String,
        annotation: Option<Type>,
        value: Expr,
    },
    Assign(String, Expr),
    Return(Option<Expr>),
    Assert(Expr),
    Expr(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    While(Expr, Vec<Stmt>),
    For(String, Expr, Vec<Stmt>),
    Match(Expr, Vec<MatchArm>),
}
#[derive(Clone, Debug)]
pub struct MatchArm {
    pub variant: String,
    pub binding: Option<String>,
    pub body: Vec<Stmt>,
}
#[derive(Clone, Debug)]
pub struct Function {
    pub generics: Vec<String>,
    pub bounds: Vec<Option<usize>>,
    pub name: String,
    pub public: bool,
    pub params: Vec<Param>,
    pub result: Type,
    pub effects: Vec<String>,
    pub requires: Vec<Expr>,
    pub ensures: Vec<Expr>,
    pub body: Vec<Stmt>,
    pub start: usize,
    pub body_start: usize,
    pub end: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Fixture {
    Fs,
    Env,
    Net,
    Stdout,
}
impl Fixture {
    pub fn effects(self) -> &'static [&'static str] {
        match self {
            Self::Fs => &["fs.read", "fs.write", "test.fs"],
            Self::Env => &["env.read", "test.env"],
            Self::Net => &["net.connect", "test.net"],
            Self::Stdout => &["io.stdout", "test.stdout"],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Test {
    pub fixtures: Vec<Fixture>,
    pub name: String,
    pub generator: Option<(String, i64, i64)>,
    pub inputs: crate::generate::Inputs,
    pub paths: Option<usize>,
    pub targets: Vec<String>,
    pub clock_start_ms: Option<i64>,
    pub body: Vec<Stmt>,
    pub at: usize,
    pub end: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DataType {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<String>,
    pub is_trait: bool,
    pub name: String,
    pub public: bool,
    pub tagged: bool,
    pub members: Vec<(String, Type)>,
    depth: usize,
}
pub enum DataOp {
    Construct(usize, usize, Vec<Type>),
    Field(usize, usize, Type),
    Clone(usize),
}
impl Program {
    pub fn data_op(&self, name: &str) -> Option<DataOp> {
        if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return None;
        }
        let (base, op) = name.split_once('.').unwrap_or((name, ""));
        let id = self.types.iter().position(|d| d.name == base)?;
        let data = &self.types[id];
        if !data.parameters.is_empty() || (data.is_trait && matches!(op, "clone" | "")) {
            return None;
        }
        if op == "clone" {
            return Some(DataOp::Clone(id));
        }
        if op.is_empty() && !data.tagged {
            return Some(DataOp::Construct(
                id,
                0,
                data.members.iter().map(|m| m.1).collect(),
            ));
        }
        let index = data.members.iter().position(|m| m.0 == op)?;
        let ty = data.members[index].1;
        Some(if data.tagged {
            DataOp::Construct(id, index, if ty == Type::Unit { vec![] } else { vec![ty] })
        } else {
            DataOp::Field(id, index, ty)
        })
    }
    pub fn result_parts(&self, ty: Type) -> Option<(Type, Type)> {
        match ty {
            Type::ResultIntText => Some((Type::Int, Type::Text)),
            Type::ResultTextText => Some((Type::Text, Type::Text)),
            Type::Named(i) => {
                let data = &self.types[i];
                if data.tagged
                    && let [(ok, a), (err, b)] = &data.members[..]
                    && ok == "Ok"
                    && err == "Err"
                    && *a != Type::Unit
                    && *b != Type::Unit
                {
                    Some((*a, *b))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Program {
    pub types: Vec<DataType>,
    pub functions: Vec<Function>,
    pub tests: Vec<Test>,
}
#[derive(Clone, Debug, PartialEq)]
enum TokenKind {
    Id(String),
    Num(u64),
    Float(f64),
    Str(String),
    Symbol(String),
    Eof,
}
#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    start: usize,
    end: usize,
}

fn lex(source: &str) -> DResult<Vec<Token>> {
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if source[i..].starts_with("//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        let kind = if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            TokenKind::Id(source[start..i].into())
        } else if bytes[i].is_ascii_digit() {
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let decimal =
                bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
            if decimal {
                i += 1;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
            let exponent = matches!(bytes.get(i), Some(b'e' | b'E'));
            if exponent {
                i += 1;
                if matches!(bytes.get(i), Some(b'+' | b'-')) {
                    i += 1;
                }
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
            if decimal || exponent {
                TokenKind::Float(
                    source[start..i]
                        .parse::<f64>()
                        .ok()
                        .filter(|n| n.is_finite())
                        .ok_or_else(|| {
                            Diagnostic::new(
                                source,
                                start,
                                "float_literal",
                                "expected a finite Float",
                            )
                        })?,
                )
            } else {
                TokenKind::Num(source[start..i].parse().map_err(|_| {
                    Diagnostic::new(
                        source,
                        start,
                        "integer_literal",
                        "integer literal exceeds Int range",
                    )
                })?)
            }
        } else if bytes[i] == b'"' {
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < bytes.len() {
                let c = source[i..].chars().next().unwrap();
                i += c.len_utf8();
                if c == '"' {
                    closed = true;
                    break;
                }
                if c == '\\' {
                    let e = *bytes.get(i).ok_or_else(|| {
                        Diagnostic::new(source, start, "syntax", "unterminated escape")
                    })?;
                    i += 1;
                    value.push(match e {
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'"' => '"',
                        b'\\' => '\\',
                        _ => {
                            return Err(Diagnostic::new(
                                source,
                                i - 1,
                                "syntax",
                                "unsupported string escape",
                            ));
                        }
                    });
                } else {
                    value.push(c);
                }
            }
            if !closed {
                return Err(Diagnostic::new(
                    source,
                    start,
                    "syntax",
                    "unterminated string",
                ));
            }
            TokenKind::Str(value)
        } else {
            let pair = ["->", "=>", "==", "!=", "<=", ">=", "&&", "||"]
                .into_iter()
                .find(|s| source[i..].starts_with(s));
            if let Some(p) = pair {
                i += 2;
                TokenKind::Symbol(p.into())
            } else if b"{}[]():,;.+-*/%<>=!?|".contains(&bytes[i]) {
                i += 1;
                TokenKind::Symbol(source[start..i].into())
            } else {
                return Err(Diagnostic::new(source, i, "syntax", "unexpected character"));
            }
        };
        out.push(Token {
            kind,
            start,
            end: i,
        });
    }
    out.push(Token {
        kind: TokenKind::Eof,
        start: i,
        end: i,
    });
    Ok(out)
}

pub fn parse(source: &str) -> DResult<Program> {
    parse_with_types(source, Vec::new())
}
pub fn parse_with_types(source: &str, types: Vec<DataType>) -> DResult<Program> {
    if source.len() > 4 * 1024 * 1024 {
        return Err(Diagnostic::new(
            source,
            0,
            "resource_limit",
            "source exceeds 4 MiB limit",
        ));
    }
    Parser {
        source,
        tokens: lex(source)?,
        types,
        generics: Vec::new(),
        package: None,
        pos: 0,
        depth: 0,
    }
    .program()
}
struct Parser<'a> {
    package: Option<String>,
    types: Vec<DataType>,
    generics: Vec<String>,
    source: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}
impl Parser<'_> {
    fn current(&self) -> &Token {
        &self.tokens[self.pos]
    }
    fn at(&self, value: &str) -> bool {
        matches!(&self.current().kind, TokenKind::Id(s) | TokenKind::Symbol(s) if s == value)
    }
    fn eat(&mut self, value: &str) -> bool {
        if self.at(value) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn error<T>(&self, message: impl Into<String>) -> DResult<T> {
        Err(Diagnostic::new(
            self.source,
            self.current().start,
            "syntax",
            message,
        ))
    }
    fn expect(&mut self, value: &str) -> DResult<()> {
        if self.eat(value) {
            Ok(())
        } else {
            self.error(format!("expected '{value}'"))
        }
    }
    fn ident(&mut self) -> DResult<String> {
        if let TokenKind::Id(s) = self.current().kind.clone() {
            self.pos += 1;
            Ok(s)
        } else {
            self.error("expected identifier")
        }
    }
    fn string(&mut self) -> DResult<String> {
        if let TokenKind::Str(s) = self.current().kind.clone() {
            self.pos += 1;
            Ok(s)
        } else {
            self.error("expected quoted string")
        }
    }
    fn ty(&mut self) -> DResult<Type> {
        match self.ident()?.as_str() {
            "Int" => Ok(Type::Int),
            "Float" => Ok(Type::Float),
            name if Width::parse(name).is_some() => Ok(Type::Narrow(Width::parse(name).unwrap())),
            "Bool" => Ok(Type::Bool),
            "Text" => Ok(Type::Text),
            "Unit" => Ok(Type::Unit),
            "Channel" => {
                self.expect("<")?;
                self.expect("Int")?;
                self.expect(">")?;
                Ok(Type::ChannelInt)
            }
            "List" => {
                self.expect("<")?;
                self.expect("Int")?;
                self.expect(">")?;
                Ok(Type::ListInt)
            }
            "Option" => {
                self.expect("<")?;
                self.expect("Int")?;
                self.expect(">")?;
                Ok(Type::OptionInt)
            }
            "Result" => {
                self.expect("<")?;
                let payload = self.ident()?;
                if payload != "Int" && payload != "Text" {
                    return self.error("Result supports Int or Text success payloads");
                }
                self.expect(",")?;
                self.expect("Text")?;
                self.expect(">")?;
                Ok(if payload == "Int" {
                    Type::ResultIntText
                } else {
                    Type::ResultTextText
                })
            }
            name => {
                if let Some(i) = self.generics.iter().position(|x| x == name) {
                    return Ok(Type::Generic(i));
                }
                if let Some(i) = self.types.iter().position(|ty| ty.name == name) {
                    if self.types[i].is_trait {
                        return self.error("use a trait as a type parameter bound");
                    }
                    return Ok(Type::Named(self.specialize(i)?));
                }
                self.error(format!(
                    "unknown type '{name}'. Declare structs and enums before use"
                ))
            }
        }
    }
    fn concrete_name(&self, ty: Type) -> String {
        match ty {
            Type::Named(i) => self.types[i].name.clone(),
            Type::Narrow(w) => format!("{w:?}"),
            Type::ChannelInt => "Channel<Int>".into(),
            Type::ListInt => "List<Int>".into(),
            Type::OptionInt => "Option<Int>".into(),
            Type::ResultIntText => "Result<Int,Text>".into(),
            Type::ResultTextText => "Result<Text,Text>".into(),
            _ => format!("{ty:?}"),
        }
    }

    // Intern each distinct instantiation once. Templates never reach lowering.
    fn specialize(&mut self, id: usize) -> DResult<usize> {
        let count = self.types[id].parameters.len();
        if count == 0 {
            return Ok(id);
        }
        self.enter()?;
        self.expect("<")?;
        let mut args = Vec::new();
        for i in 0..count {
            if i != 0 {
                self.expect(",")?;
            }
            let arg = self.ty()?;
            if matches!(arg, Type::Unit | Type::Generic(_)) {
                return self.error("a data type needs concrete, storable arguments");
            }
            args.push(arg);
        }
        self.expect(">")?;
        self.depth -= 1;
        let args_label = args
            .iter()
            .map(|t| self.concrete_name(*t))
            .collect::<Vec<_>>()
            .join(",");
        let name = format!("{}<{args_label}>", self.types[id].name);
        if let Some(existing) = self.types.iter().position(|t| t.name == name) {
            return Ok(existing);
        }
        if self.types.len() >= 4096 || name.len() > 4096 {
            return self.error("too many or overly complex type instantiations");
        }
        let mut data = self.types[id].clone();
        data.name = name;
        data.parameters.clear();
        for (_, ty) in &mut data.members {
            if let Type::Generic(i) = ty {
                *ty = args[*i];
            }
            if let Type::Named(i) = ty {
                data.depth = data.depth.max(self.types[*i].depth + 1);
            }
        }
        if data.depth > 32 {
            return self.error("data types allow 32 levels of nesting");
        }
        self.types.push(data);
        Ok(self.types.len() - 1)
    }

    fn expression_name(&mut self) -> DResult<String> {
        let mut name = self.ident()?;
        if name.starts_with(|c: char| c.is_ascii_uppercase())
            && self.at("<")
            && let Some(id) = self
                .types
                .iter()
                .position(|t| t.name == name && !t.parameters.is_empty())
        {
            let instance = self.specialize(id)?;
            name = self.types[instance].name.clone();
        }
        while self.eat(".") {
            name.push('.');
            name.push_str(&self.ident()?);
        }
        Ok(name)
    }

    fn path(&mut self) -> DResult<String> {
        let mut s = self.ident()?;
        while self.eat(".") {
            s.push('.');
            s.push_str(&self.ident()?);
        }
        Ok(s)
    }
    fn integer(&mut self) -> DResult<i64> {
        let negative = self.eat("-");
        if let TokenKind::Num(n) = self.current().kind {
            self.pos += 1;
            let value = if negative { -(n as i128) } else { n as i128 };
            i64::try_from(value).map_err(|_| {
                Diagnostic::new(
                    self.source,
                    self.tokens[self.pos - 1].start,
                    "integer_literal",
                    "integer literal exceeds Int range",
                )
            })
        } else {
            self.error("expected integer bound")
        }
    }
    fn domain(&mut self) -> DResult<crate::generate::Domain> {
        use crate::generate::Domain;
        self.enter()?;
        let generator = self.path()?;
        self.expect("(")?;
        let domain = match generator.as_str() {
            "gen.int" | "gen.list" => {
                self.expect("min")?;
                self.expect(":")?;
                let min = self.integer()?;
                self.expect(",")?;
                self.expect("max")?;
                self.expect(":")?;
                let max = self.integer()?;
                if min > max {
                    return self.error("generator minimum exceeds maximum");
                }
                if generator == "gen.int" {
                    Domain::Int(min, max)
                } else {
                    self.expect(",")?;
                    self.expect("length")?;
                    self.expect(":")?;
                    let length = self.integer()?;
                    if !(0..=256).contains(&length) {
                        return self.error("list generator length must be 0..256");
                    }
                    Domain::List(min, max, length as usize)
                }
            }
            "gen.bool" => Domain::Bool,
            "gen.record" => {
                let Type::Named(id) = self.ty()? else {
                    return self.error("gen.record needs a struct type");
                };
                if self.types[id].tagged {
                    return self.error("gen.record needs a struct type");
                }
                let mut fields = Vec::new();
                for (field, ty) in self.types[id].members.clone() {
                    self.expect(",")?;
                    if field.len() > 128 {
                        return self.error("generated field names must fit in 128 bytes");
                    }
                    let domain = self.domain()?;
                    if domain.ty() != ty {
                        return self.error(format!("wrong generator for field {field}"));
                    }
                    fields.push((field, domain));
                }
                Domain::Record(id, fields)
            }
            _ => return self.error("expected gen.int, gen.bool, gen.list or gen.record"),
        };
        self.expect(")")?;
        self.depth -= 1;
        Ok(domain)
    }
    fn type_name(&mut self) -> DResult<String> {
        let name = self.ident()?;
        if !name.starts_with(|c: char| c.is_ascii_uppercase())
            || matches!(
                name.as_str(),
                "Channel"
                    | "Float"
                    | "Int"
                    | "Text"
                    | "Bool"
                    | "Unit"
                    | "Option"
                    | "List"
                    | "Result"
            )
            || Width::parse(&name).is_some()
            || self.types.iter().any(|t| t.name == name)
        {
            return self.error("type names must be unique, start with an uppercase letter and avoid built-in types");
        }
        Ok(name)
    }
    fn data_type(&mut self, public: bool) -> DResult<()> {
        let tagged = self.eat("enum");
        let is_trait = !tagged && self.eat("trait");
        if !tagged && !is_trait {
            self.expect("struct")?;
        }
        let name = self.type_name()?;
        if !is_trait && self.eat("<") {
            loop {
                let t = self.type_name()?;
                if self.generics.contains(&t) || t == name || self.generics.len() >= 16 {
                    return self.error("data types need up to 16 distinct type parameters");
                }
                self.generics.push(t);
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(">")?;
        }
        self.expect("{")?;
        let mut members = Vec::new();
        let mut depth = 1;
        while !self.eat("}") {
            let field = self.ident()?;
            if field == "clone" || members.iter().any(|(n, _)| *n == field) {
                return self.error("duplicate or reserved member name");
            }
            let ty = if tagged && !self.at("(") {
                Type::Unit
            } else {
                self.expect(if tagged { "(" } else { ":" })?;
                let ty = self.ty()?;
                if ty == Type::Unit {
                    return self.error("Unit cannot be stored");
                }
                if tagged {
                    self.expect(")")?;
                }
                ty
            };
            if let Type::Named(i) = ty {
                depth = depth.max(self.types[i].depth + 1);
            }
            if depth > 32 || members.len() >= 256 {
                return self.error("data types allow 256 members and 32 levels of nesting");
            }
            members.push((field, ty));
            if !self.at("}") {
                self.expect(",")?;
            }
        }
        if members.is_empty() {
            return self.error("data types require at least one member");
        }
        self.types.push(DataType {
            parameters: std::mem::take(&mut self.generics),
            is_trait,
            name,
            tagged,
            members,
            public,
            depth,
        });
        Ok(())
    }
    fn qualified(&self, name: String) -> String {
        if let Some(namespace) = &self.package
            && !name.contains('.')
            && name != "hole"
        {
            format!("{namespace}.{name}")
        } else {
            name
        }
    }
    fn program(&mut self) -> DResult<Program> {
        let mut functions = Vec::new();
        let mut tests = Vec::new();
        let mut namespaces = std::collections::BTreeSet::new();
        while self.current().kind != TokenKind::Eof {
            let start = self.current().start;
            if self.package.is_some() && self.eat("}") {
                self.package = None;
                continue;
            }
            if self.package.is_none() && self.eat("package") {
                let name = self.ident()?;
                if !name.starts_with(|c: char| c.is_ascii_lowercase())
                    || matches!(
                        name.as_str(),
                        "float"
                            | "channel"
                            | "bytes"
                            | "int"
                            | "clock"
                            | "csv"
                            | "dotenv"
                            | "env"
                            | "fs"
                            | "http"
                            | "io"
                            | "json"
                            | "list"
                            | "net"
                            | "option"
                            | "parallel"
                            | "process"
                            | "result"
                            | "sse"
                            | "task"
                            | "tcp"
                            | "test"
                            | "text"
                            | "udp"
                            | "websocket"
                            | "xml"
                            | "gen"
                            | "hole"
                            | "edit"
                            | "take"
                            | "true"
                            | "false"
                            | "if"
                            | "else"
                            | "for"
                            | "while"
                            | "match"
                            | "assert"
                            | "let"
                            | "return"
                            | "var"
                    )
                    || !namespaces.insert(name.clone())
                {
                    return self.error(
                        "packages need a unique lowercase namespace outside the standard library",
                    );
                }
                self.expect("{")?;
                self.package = Some(name);
                continue;
            }
            let public = self.eat("pub");
            if self.package.is_some() && !self.at("fn") {
                return self.error("a package block can contain only functions");
            }
            if self.at("struct") || self.at("enum") || self.at("trait") {
                self.data_type(public)?;
            } else if self.eat("fn") {
                let local = self.ident()?;
                let name = self.qualified(local);
                let mut bounds = Vec::new();
                if self.eat("<") {
                    loop {
                        let ty = self.type_name()?;
                        if self.generics.contains(&ty) {
                            return self.error("duplicate type parameter");
                        }
                        self.generics.push(ty);
                        let bound = if self.eat(":") {
                            let trait_name = self.ident()?;
                            let Some(id) = self
                                .types
                                .iter()
                                .position(|t| t.name == trait_name && t.is_trait)
                            else {
                                return self.error("unknown trait bound");
                            };
                            Some(id)
                        } else {
                            None
                        };
                        bounds.push(bound);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect(">")?;
                }
                self.expect("(")?;
                let mut params = Vec::new();
                if !self.at(")") {
                    loop {
                        let name = self.ident()?;
                        self.expect(":")?;
                        let mode = if self.eat("read") {
                            Mode::Read
                        } else if self.eat("take") {
                            Mode::Take
                        } else if self.eat("edit") {
                            Mode::Edit
                        } else {
                            Mode::Value
                        };
                        let ty = self.ty()?;
                        params.push(Param { name, mode, ty });
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                self.expect(")")?;
                let result = if self.eat("->") {
                    self.ty()?
                } else {
                    Type::Unit
                };
                let mut effects = Vec::new();
                let mut requires = Vec::new();
                let mut ensures = Vec::new();
                loop {
                    if self.eat("effects") {
                        self.expect("{")?;
                        if !self.at("}") {
                            loop {
                                effects.push(self.path()?);
                                if !self.eat(",") {
                                    break;
                                }
                            }
                        }
                        self.expect("}")?;
                    } else if self.eat("requires") {
                        requires.push(self.expr(0)?);
                    } else if self.eat("ensures") {
                        ensures.push(self.expr(0)?);
                    } else {
                        break;
                    }
                }
                let body_start = self.current().start;
                let body = self.block()?;
                let end = self.tokens[self.pos - 1].end;
                for i in 0..self.generics.len() {
                    if !params.iter().any(|p| p.ty == Type::Generic(i)) {
                        return self
                            .error("each type parameter must occur in the input parameters");
                    }
                }
                functions.push(Function {
                    bounds,
                    generics: std::mem::take(&mut self.generics),
                    name,
                    public,
                    params,
                    result,
                    effects,
                    requires,
                    ensures,
                    body,
                    start,
                    body_start,
                    end,
                });
            } else if !public && (self.at("test") || self.at("property") || self.at("model")) {
                let model = self.eat("model");
                let property = model || self.eat("property");
                if !property {
                    self.expect("test")?;
                }
                let name = self.string()?;
                let mut inputs = Vec::new();
                if property {
                    self.expect("(")?;
                    loop {
                        let variable = self.ident()?;
                        if variable.len() > 128 {
                            return self.error("generated variable names must fit in 128 bytes");
                        }
                        self.expect("in")?;
                        let domain = self.domain()?;
                        inputs.push((variable, domain));
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                }
                // Preserve the original scalar generator ABI, including its edge order.
                let generator = if !model
                    && let [(name, crate::generate::Domain::Int(min, max))] = &inputs[..]
                {
                    let scalar = Some((name.clone(), *min, *max));
                    inputs.clear();
                    scalar
                } else {
                    None
                };
                if crate::generate::slots(&inputs) > 512 {
                    return self.error("generated case exceeds 512 scalar slots");
                }
                let paths = model.then(|| crate::generate::count(&inputs));
                if paths.is_some_and(|n| n > 1_000_000) {
                    return self.error("model domain exceeds 1000000 paths");
                }
                let mut targets = Vec::new();
                if model && self.eat("reaches") {
                    self.expect("(")?;
                    loop {
                        let label = self.string()?;
                        if label.is_empty()
                            || label.len() > 128
                            || targets.len() >= 63
                            || targets.contains(&label)
                        {
                            return self.error("models allow up to 63 unique nonempty targets of at most 128 bytes");
                        }
                        targets.push(label);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                }
                let mut clock_start_ms = None;
                let mut fixtures = Vec::new();
                if self.eat("with") {
                    loop {
                        if self.eat("clock") {
                            if clock_start_ms.is_some() {
                                return self.error("duplicate clock fixture");
                            }
                            self.expect("(")?;
                            let start_ms = self.integer()?;
                            if start_ms < 0 {
                                return self.error("test clock start must be nonnegative");
                            }
                            self.expect(")")?;
                            clock_start_ms = Some(start_ms);
                        } else {
                            let fixture = match self.ident()?.as_str() {
                                "fs" => Fixture::Fs,
                                "env" => Fixture::Env,
                                "net" => Fixture::Net,
                                "stdout" => Fixture::Stdout,
                                _ => {
                                    return self
                                        .error("expected fs, env, net, stdout or clock(START_MS)");
                                }
                            };
                            if fixtures.contains(&fixture) {
                                return self.error("duplicate test fixture");
                            }
                            fixtures.push(fixture);
                        }
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                tests.push(Test {
                    fixtures,
                    name,
                    generator,
                    inputs,
                    paths,
                    targets,
                    clock_start_ms,
                    body: self.block()?,
                    at: start,
                    end: self.tokens[self.pos - 1].end,
                });
            } else {
                return self.error("expected struct, enum, fn, test, or property");
            }
        }
        if self.package.is_some() {
            return self.error("unclosed package block");
        }
        Ok(Program {
            types: std::mem::take(&mut self.types),
            functions,
            tests,
        })
    }
    fn block(&mut self) -> DResult<Vec<Stmt>> {
        self.enter()?;
        let result = self.block_inner();
        self.depth -= 1;
        result
    }
    fn enter(&mut self) -> DResult<()> {
        if self.depth >= 64 {
            return Err(Diagnostic::new(
                self.source,
                self.current().start,
                "resource_limit",
                "syntax nesting exceeds 64 levels",
            ));
        }
        self.depth += 1;
        Ok(())
    }
    fn block_inner(&mut self) -> DResult<Vec<Stmt>> {
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.eat("}") {
            if self.current().kind == TokenKind::Eof {
                return self.error("unclosed block");
            }
            let at = self.current().start;
            let kind = if self.at("let") || self.at("var") {
                let mutable = self.eat("var");
                if !mutable {
                    self.expect("let")?;
                }
                let name = self.ident()?;
                let annotation = if self.eat(":") {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.expect("=")?;
                StmtKind::Bind {
                    mutable,
                    name,
                    annotation,
                    value: self.expr(0)?,
                    propagate: self.eat("?"),
                }
            } else if self.eat("return") {
                StmtKind::Return(if self.at("}") || self.at(";") {
                    None
                } else {
                    Some(self.expr(0)?)
                })
            } else if self.eat("assert") {
                StmtKind::Assert(self.expr(0)?)
            } else if self.eat("if") {
                let condition = self.expr(0)?;
                let yes = self.block()?;
                let no = if self.eat("else") {
                    self.block()?
                } else {
                    Vec::new()
                };
                StmtKind::If(condition, yes, no)
            } else if self.eat("while") {
                let condition = self.expr(0)?;
                StmtKind::While(condition, self.block()?)
            } else if self.eat("for") {
                let name = self.ident()?;
                self.expect("in")?;
                let values = self.expr(0)?;
                StmtKind::For(name, values, self.block()?)
            } else if self.eat("match") {
                let value = self.expr(0)?;
                self.expect("{")?;
                let mut arms = Vec::new();
                while !self.eat("}") {
                    let variant = self.ident()?;
                    let binding = if self.eat("(") {
                        let name = self.ident()?;
                        self.expect(")")?;
                        Some(name)
                    } else {
                        None
                    };
                    self.expect("=>")?;
                    arms.push(MatchArm {
                        variant,
                        binding,
                        body: self.block()?,
                    });
                    self.eat(",");
                }
                StmtKind::Match(value, arms)
            } else {
                let expr = self.expr(0)?;
                if self.eat("=") {
                    if let ExprKind::Var(name) = expr.kind {
                        StmtKind::Assign(name, self.expr(0)?)
                    } else {
                        return self.error("assignment needs a variable");
                    }
                } else {
                    StmtKind::Expr(expr)
                }
            };
            self.eat(";");
            out.push(Stmt { kind, at });
        }
        Ok(out)
    }
    fn expr(&mut self, min: u8) -> DResult<Expr> {
        self.enter()?;
        let result = self.expr_inner(min);
        self.depth -= 1;
        result
    }
    fn expr_inner(&mut self, min: u8) -> DResult<Expr> {
        let at = self.current().start;
        let mut lhs = if self.eat("-") {
            if matches!(self.current().kind, TokenKind::Num(9223372036854775808)) {
                self.pos += 1;
                Expr {
                    at,
                    kind: ExprKind::Int(i64::MIN),
                }
            } else {
                Expr {
                    at,
                    kind: ExprKind::Unary("-".into(), Box::new(self.expr(7)?)),
                }
            }
        } else if self.eat("!") {
            Expr {
                at,
                kind: ExprKind::Unary("!".into(), Box::new(self.expr(7)?)),
            }
        } else if self.eat("[") {
            let mut values = Vec::new();
            if !self.at("]") {
                loop {
                    values.push(self.expr(0)?);
                    if !self.eat(",") {
                        break;
                    }
                }
            }
            self.expect("]")?;
            Expr {
                at,
                kind: ExprKind::List(values),
            }
        } else if self.eat("edit") {
            Expr {
                at,
                kind: ExprKind::Edit(self.ident()?),
            }
        } else if self.eat("take") {
            Expr {
                at,
                kind: ExprKind::Move(self.ident()?),
            }
        } else if self.eat("(") {
            let e = self.expr(0)?;
            self.expect(")")?;
            e
        } else {
            match self.current().kind.clone() {
                TokenKind::Float(n) => {
                    self.pos += 1;
                    Expr {
                        at,
                        kind: ExprKind::Float(n),
                    }
                }
                TokenKind::Num(n) => {
                    self.pos += 1;
                    Expr {
                        at,
                        kind: ExprKind::Int(i64::try_from(n).map_err(|_| {
                            Diagnostic::new(
                                self.source,
                                at,
                                "integer_literal",
                                "integer literal exceeds Int range",
                            )
                        })?),
                    }
                }
                TokenKind::Str(s) => {
                    self.pos += 1;
                    Expr {
                        at,
                        kind: ExprKind::Text(s),
                    }
                }
                TokenKind::Id(s) if s == "true" || s == "false" => {
                    self.pos += 1;
                    Expr {
                        at,
                        kind: ExprKind::Bool(s == "true"),
                    }
                }
                TokenKind::Id(_) => {
                    let name = self.expression_name()?;
                    let kind = if matches!(name.as_str(), "list.map" | "list.filter" | "list.fold")
                    {
                        self.expect("(")?;
                        let input = Box::new(self.expr(0)?);
                        self.expect(",")?;
                        let seed = if name == "list.fold" {
                            let value = Box::new(self.expr(0)?);
                            self.expect(",")?;
                            self.expect("|")?;
                            let acc = self.ident()?;
                            self.expect(",")?;
                            Some((acc, value))
                        } else {
                            self.expect("|")?;
                            None
                        };
                        let item = self.ident()?;
                        self.expect("|")?;
                        let body = Box::new(self.expr(0)?);
                        self.expect(")")?;
                        ExprKind::Transform {
                            op: name,
                            input,
                            seed,
                            item,
                            body,
                        }
                    } else if self.eat("(") {
                        let mut args = Vec::new();
                        if !self.at(")") {
                            loop {
                                args.push(self.expr(0)?);
                                if !self.eat(",") {
                                    break;
                                }
                            }
                        }
                        self.expect(")")?;
                        let callback = match name.as_str() {
                            "parallel.map" | "task.publish" | "task.scope" | "http.serve" => {
                                Some(1)
                            }
                            "http.serve_app" | "http.serve_api" => Some(2),
                            _ => None,
                        };
                        if let Some(i) = callback
                            && let Some(Expr {
                                kind: ExprKind::Var(worker),
                                ..
                            }) = args.get_mut(i)
                        {
                            *worker = self.qualified(worker.clone());
                        }
                        ExprKind::Call(self.qualified(name), args)
                    } else {
                        ExprKind::Var(name)
                    };
                    Expr { at, kind }
                }
                _ => return self.error("expected expression"),
            }
        };
        let mut operators = 0;
        while let TokenKind::Symbol(symbol) = &self.current().kind {
            let op = symbol.clone();
            let prec = match op.as_str() {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" => 3,
                "<" | "<=" | ">" | ">=" => 4,
                "+" | "-" => 5,
                "*" | "/" | "%" => 6,
                _ => break,
            };
            if prec < min {
                break;
            }
            operators += 1;
            if operators > 64 {
                return Err(Diagnostic::new(
                    self.source,
                    at,
                    "resource_limit",
                    "expression exceeds 64 operators; split into local bindings",
                ));
            }
            self.pos += 1;
            let rhs = self.expr(prec + 1)?;
            lhs = Expr {
                at,
                kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
            };
        }
        Ok(lhs)
    }
}
