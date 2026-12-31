//! An import-free WebAssembly library target for checked scalar kernels.
//! Reject unsupported reachable code before publishing an output file.
use crate::{
    Analysis, Program, Result,
    syntax::{Expr, ExprKind, Function, Stmt, StmtKind, Type},
};
use std::collections::{BTreeMap, BTreeSet};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, FunctionSection, Instruction,
    Instruction::*, Module, TypeSection, ValType,
};

fn scalar(ty: Type) -> Result<ValType> {
    match ty {
        Type::Int => Ok(ValType::I64),
        Type::Bool => Ok(ValType::I32),
        _ => Err(format!(
            "unsupported Wasm value {ty:?}, expected Int or Bool"
        )),
    }
}
type Op = Instruction<'static>;
const EMPTY: BlockType = BlockType::Empty;
const BOOL: BlockType = BlockType::Result(ValType::I32);
const TRAP: [Op; 3] = [If(EMPTY), Unreachable, End];

// Keep the stack machine's wrapping arithmetic behind four checked helpers.
// The two operands are evaluated exactly once before calling a helper.
fn arithmetic(code: &mut CodeSection) {
    for (i, op) in [I64Add, I64Sub, I64Mul, I64RemS].into_iter().enumerate() {
        let mut f = wasm_encoder::Function::new([(1, ValType::I64)]);
        let mut ops = vec![LocalGet(0), LocalGet(1), op, LocalSet(2)];
        match i {
            // Signed overflow iff the sign of both inputs differs from the
            // sum, or the signs of the inputs and of lhs/difference differ.
            0 | 1 => ops.extend([
                LocalGet(0),
                LocalGet(if i == 0 { 2 } else { 1 }),
                I64Xor,
                LocalGet(if i == 0 { 1 } else { 0 }),
                LocalGet(2),
                I64Xor,
                I64And,
                I64Const(0),
                I64LtS,
            ]),
            // Wasm div_s also traps on MIN / -1.
            2 => ops.extend([
                LocalGet(1),
                I64Eqz,
                If(BOOL),
                I32Const(0),
                Else,
                LocalGet(2),
                LocalGet(1),
                I64DivS,
                LocalGet(0),
                I64Ne,
                End,
            ]),
            // Wasm rem_s returns zero for MIN % -1. Keel traps.
            _ => ops.extend([
                LocalGet(0),
                I64Const(i64::MIN),
                I64Eq,
                LocalGet(1),
                I64Const(-1),
                I64Eq,
                I32And,
            ]),
        }
        for ins in ops.into_iter().chain(TRAP).chain([LocalGet(2), End]) {
            f.instruction(&ins);
        }
        code.function(&f);
    }
}
struct Lower<'a> {
    func: &'a Function,
    ids: &'a BTreeMap<&'a str, (u32, Type)>,
    locals: Vec<ValType>,
    bindings: BTreeMap<String, (u32, Type)>,
    result: Option<u32>,
    ops: Vec<Op>,
}
impl Lower<'_> {
    fn slot(&mut self, ty: Type) -> Result<u32> {
        let index = (self.func.params.len() + self.locals.len()) as u32;
        self.locals.push(scalar(ty)?);
        Ok(index)
    }
    fn expr(&mut self, e: &Expr) -> Result<Type> {
        use ExprKind::*;
        let (instruction, ty) = match &e.kind {
            Int(n) => (I64Const(*n), Type::Int),
            Bool(b) => (I32Const(i32::from(*b)), Type::Bool),
            Var(name) => {
                let (index, ty) = self.bindings[name];
                (LocalGet(index), ty)
            }
            Unary(op, inner) => {
                if op == "!" {
                    self.expr(inner)?;
                    (I32Eqz, Type::Bool)
                } else {
                    self.ops.push(I64Const(0));
                    self.expr(inner)?;
                    (Instruction::Call(1), Type::Int)
                }
            }
            Binary(op, a, b) => {
                let ty = self.expr(a)?;
                if op == "&&" || op == "||" {
                    self.ops.push(If(BOOL));
                    if op == "&&" {
                        self.expr(b)?;
                        self.ops.extend([Else, I32Const(0)]);
                    } else {
                        self.ops.extend([I32Const(1), Else]);
                        self.expr(b)?;
                    }
                    (End, Type::Bool)
                } else {
                    self.expr(b)?;
                    match op.as_str() {
                        "+" => (Instruction::Call(0), Type::Int),
                        "-" => (Instruction::Call(1), Type::Int),
                        "*" => (Instruction::Call(2), Type::Int),
                        "/" => (I64DivS, Type::Int),
                        "%" => (Instruction::Call(3), Type::Int),
                        "<" => (I64LtS, Type::Bool),
                        "<=" => (I64LeS, Type::Bool),
                        ">" => (I64GtS, Type::Bool),
                        ">=" => (I64GeS, Type::Bool),
                        "==" => (if ty == Type::Bool { I32Eq } else { I64Eq }, Type::Bool),
                        "!=" => (if ty == Type::Bool { I32Ne } else { I64Ne }, Type::Bool),
                        _ => return Err(format!("unsupported operator {op}")),
                    }
                }
            }
            ExprKind::Call(name, args) => {
                let (idx, ty) = self
                    .ids
                    .get(name.as_str())
                    .copied()
                    .ok_or_else(|| format!("unsupported call '{name}' at byte {}", e.at))?;
                for arg in args {
                    self.expr(arg)?;
                }
                (Instruction::Call(idx), ty)
            }
            _ => {
                return Err(format!(
                    "unsupported non-scalar expression at byte {}",
                    e.at
                ));
            }
        };
        self.ops.push(instruction);
        Ok(ty)
    }
    fn assertion(&mut self, e: &Expr) -> Result<()> {
        self.expr(e)?;
        self.ops.push(I32Eqz);
        self.ops.extend(TRAP);
        Ok(())
    }
    fn finish_path(&mut self) -> Result<()> {
        if let Some(index) = self.result {
            self.ops.push(LocalSet(index));
        }
        for e in &self.func.ensures {
            self.assertion(e)?;
        }
        if let Some(index) = self.result {
            self.ops.push(LocalGet(index));
        }
        self.ops.push(Return);
        Ok(())
    }
    fn block(&mut self, body: &[Stmt]) -> Result<()> {
        let outer = self.bindings.clone();
        for s in body {
            match &s.kind {
                StmtKind::Bind {
                    name,
                    value,
                    propagate: false,
                    ..
                } => {
                    let ty = self.expr(value)?;
                    let index = self.slot(ty)?;
                    self.bindings.insert(name.clone(), (index, ty));
                    self.ops.push(LocalSet(index));
                }
                StmtKind::Assign(name, e) => {
                    self.expr(e)?;
                    self.ops.push(LocalSet(self.bindings[name].0));
                }
                StmtKind::Expr(e) => {
                    if self.expr(e)? != Type::Unit {
                        self.ops.push(Drop);
                    }
                }
                StmtKind::Assert(e) => self.assertion(e)?,
                StmtKind::Return(value) => {
                    if let Some(e) = value {
                        self.expr(e)?;
                    }
                    self.finish_path()?;
                }
                StmtKind::If(cond, yes, no) => {
                    self.expr(cond)?;
                    self.ops.push(If(EMPTY));
                    self.block(yes)?;
                    self.ops.push(Else);
                    self.block(no)?;
                    self.ops.push(End);
                }
                StmtKind::While(cond, body) => {
                    self.ops.extend([Block(EMPTY), Loop(EMPTY)]);
                    self.expr(cond)?;
                    self.ops.extend([I32Eqz, BrIf(1)]);
                    self.block(body)?;
                    self.ops.extend([Br(0), End, End]);
                }
                _ => return Err(format!("unsupported statement at byte {}", s.at)),
            }
        }
        self.bindings = outer;
        Ok(())
    }
    fn lower(mut self) -> Result<wasm_encoder::Function> {
        for (i, p) in self.func.params.iter().enumerate() {
            self.bindings.insert(p.name.clone(), (i as u32, p.ty));
            if p.ty == Type::Bool {
                self.ops.extend([LocalGet(i as u32), I32Const(1), I32GtU]);
                self.ops.extend(TRAP);
            }
        }
        if self.func.result != Type::Unit {
            let index = self.slot(self.func.result)?;
            self.result = Some(index);
            self.bindings
                .insert("result".into(), (index, self.func.result));
        }
        for e in &self.func.requires {
            self.assertion(e)?;
        }
        self.block(&self.func.body)?;
        if self.result.is_none() {
            self.finish_path()?;
        } else {
            self.ops.push(Unreachable);
        }
        self.ops.push(End);
        let mut f = wasm_encoder::Function::new_with_locals_types(self.locals);
        for ins in self.ops {
            f.instruction(&ins);
        }
        Ok(f)
    }
}

pub fn emit(program: &Program, analysis: &Analysis) -> Result<(Vec<u8>, Vec<String>)> {
    let exported = |f: &Function| f.public && !f.name.contains('.');
    let mut pending: Vec<_> = program
        .functions
        .iter()
        .filter(|f| exported(f))
        .map(|f| f.name.as_str())
        .collect();
    if pending.is_empty() {
        return Err("Wasm needs a top-level pub fn export".into());
    }
    let mut needed = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if needed.insert(name)
            && let Some(calls) = analysis.calls.get(name)
        {
            pending.extend(calls.iter().map(String::as_str));
        }
    }
    let functions = program
        .functions
        .iter()
        .filter(|f| needed.contains(f.name.as_str()))
        .collect::<Vec<_>>();
    let ids = functions
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.as_str(), (4 + i as u32, f.result)))
        .collect();
    let mut types = TypeSection::new();
    let mut decl = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut names = Vec::new();
    let mut code = CodeSection::new();
    types.ty().function([ValType::I64; 2], [ValType::I64]);
    for _ in 0..4 {
        decl.function(0);
    }
    arithmetic(&mut code);
    for (i, f) in functions.into_iter().enumerate() {
        if !f.effects.is_empty() || !f.generics.is_empty() {
            return Err(format!(
                "Wasm needs a pure concrete signature for '{}'",
                f.name
            ));
        }
        let params = f
            .params
            .iter()
            .map(|p| scalar(p.ty))
            .collect::<Result<Vec<_>>>()?;
        let result = if f.result == Type::Unit {
            None
        } else {
            Some(scalar(f.result)?)
        };
        types.ty().function(params, result);
        decl.function(i as u32 + 1);
        if exported(f) {
            exports.export(&f.name, ExportKind::Func, i as u32 + 4);
            names.push(f.name.clone());
        }
        let lower = Lower {
            func: f,
            ids: &ids,
            locals: vec![],
            bindings: BTreeMap::new(),
            result: None,
            ops: vec![],
        };
        code.function(
            &lower
                .lower()
                .map_err(|e| format!("Wasm '{}': {e}", f.name))?,
        );
    }
    let mut module = Module::new();
    module
        .section(&types)
        .section(&decl)
        .section(&exports)
        .section(&code);
    Ok((module.finish(), names))
}
