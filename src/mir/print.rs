//! The MIR as `--emit=mir` prints it: each body's signature, its locals,
//! then one line per block.

use super::{
    Aggregate, BinOp, Body, Callee, Const, Operand, Place, Projection, Rvalue, Statement,
    Terminator, Ty, UnOp,
};

/// The program's tables, one line each, then every body, in order,
/// separated by blank lines.
pub fn print(program: &super::Program) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !program.tables.is_empty() {
        parts.push(program.tables.iter().map(table).collect());
    }
    parts.extend(program.bodies.iter().map(body));
    parts.join("\n")
}

/// `table Circle as Shape { area: Circle.area@Shape, … }`.
fn table(table: &super::Table) -> String {
    let methods: Vec<String> = (table.methods.iter())
        .map(|(name, body)| format!("{name}: {body}"))
        .collect();
    format!("table {} {{ {} }}\n", table.name, methods.join(", "))
}

fn body(body: &Body) -> String {
    let mut out = String::new();
    let params: Vec<String> = (1..=body.params as usize)
        .map(|i| {
            let lent = if body.mutable.contains(&super::Local(i as u32)) {
                "mut "
            } else {
                ""
            };
            format!("{lent}_{i}: {}", ty(&body.locals[i].ty))
        })
        .collect();
    // Written as Lugha writes a signature: no type for one returning `()`.
    let ret = match &body.locals[0].ty {
        Ty::Unit => String::new(),
        other => format!(": {}", ty(other)),
    };
    out.push_str(&format!("fun {}({}){ret}\n", body.name, params.join(", ")));
    for (i, local) in body
        .locals
        .iter()
        .enumerate()
        .skip(body.params as usize + 1)
    {
        out.push_str(&format!("  let _{i}: {}", ty(&local.ty)));
        match &local.name {
            Some(name) => out.push_str(&format!("  // {name}\n")),
            None => out.push('\n'),
        }
    }
    for (i, block) in body.blocks.iter().enumerate() {
        let mut parts: Vec<String> = block.statements.iter().map(statement).collect();
        parts.push(terminator(&block.terminator));
        let unwind = block
            .unwind
            .map_or(String::new(), |u| format!(" (unwind bb{})", u.0));
        out.push_str(&format!("bb{i}{unwind}: {}\n", parts.join("; ")));
    }
    out
}

fn ty(ty: &Ty) -> String {
    match ty {
        Ty::Int(int) => int.name(),
        Ty::Bool => "bool".into(),
        Ty::Char => "char".into(),
        Ty::Unit => "()".into(),
        Ty::Float(float) => float.name().into(),
        Ty::Str => "string".into(),
        Ty::Struct(name) | Ty::Enum(name) => name.clone(),
        Ty::Option(inner) => format!("Option<{}>", self::ty(inner)),
        Ty::Ref(inner) => format!("Ref<{}>", self::ty(inner)),
        Ty::Weak(inner) => format!("Weak<{}>", self::ty(inner)),
        Ty::Array(inner) if matches!(**inner, Ty::Fun(..)) => format!("({})[]", self::ty(inner)),
        Ty::Array(inner) => format!("{}[]", self::ty(inner)),
        Ty::Env(Some(name)) => format!("env {name}"),
        Ty::Env(None) => "env".to_string(),
        Ty::Task(inner) => format!("Task<{}>", self::ty(inner)),
        Ty::Actor(name) => super::ty::actor_shown(name).to_string(),
        Ty::Sender(inner) => format!("Sender<{}>", self::ty(inner)),
        Ty::Receiver(inner) => format!("Receiver<{}>", self::ty(inner)),
        Ty::Scope => "Scope".into(),
        Ty::Resource => "$Resource".into(),
        Ty::Handle(key) | Ty::View(key, _) => key.clone(),
        Ty::Interface(name) => name.clone(),
        Ty::Fun(params, ret) => {
            let params: Vec<String> = params.iter().map(self::ty).collect();
            match &**ret {
                Ty::Unit => format!("fun({})", params.join(", ")),
                ret => format!("fun({}): {}", params.join(", "), self::ty(ret)),
            }
        }
    }
}

fn place(place: &Place) -> String {
    let mut out = format!("_{}", place.local.0);
    for step in &place.projection {
        match step {
            Projection::Field { name, .. } | Projection::Capture { name, .. } => {
                out.push_str(&format!(".{name}"));
            }
            Projection::Index(l, ..) => out.push_str(&format!("[_{}]", l.0)),
            Projection::Payload { variant, index, .. } => {
                out.push_str(&format!(".{variant}.{index}"));
            }
            Projection::Inside(inside) => out = format!("({out} as {})", ty(inside)),
        }
    }
    out
}

fn aggregate(kind: &Aggregate, ops: &[Operand]) -> String {
    let parts: Vec<String> = ops.iter().map(operand).collect();
    match kind {
        // A tuple's fields are `0`, `1`, …: written as Lugha writes a tuple.
        Aggregate::Struct { fields, .. } if fields.first().is_some_and(|f| f == "0") => {
            format!("({})", parts.join(", "))
        }
        Aggregate::Struct { name, fields } => {
            let pairs: Vec<String> = fields
                .iter()
                .zip(&parts)
                .map(|(f, v)| format!("{f}: {v}"))
                .collect();
            format!("{name} {{ {} }}", pairs.join(", "))
        }
        Aggregate::Variant { name, variant, .. } if parts.is_empty() => format!("{name}.{variant}"),
        Aggregate::Variant { name, variant, .. } => {
            format!("{name}.{variant}({})", parts.join(", "))
        }
        Aggregate::Array => format!("[{}]", parts.join(", ")),
        Aggregate::Union { name, field } => format!("{name} {{ {field}: {} }}", parts.join(", ")),
        Aggregate::Env(name, fields) => {
            let pairs: Vec<String> = (fields.iter().zip(&parts))
                .map(|((f, _), v)| format!("{f}: {v}"))
                .collect();
            match pairs.is_empty() {
                true => format!("env {name} {{}}"),
                false => format!("env {name} {{ {} }}", pairs.join(", ")),
            }
        }
    }
}

fn statement(statement: &Statement) -> String {
    let (target, rvalue) = match statement {
        Statement::Assign(target, rvalue) => (target, rvalue),
        Statement::Retain(at) => return format!("retain {}", place(at)),
        Statement::Release(at) => return format!("release {}", place(at)),
        Statement::ReleaseExcept(local, at) => {
            return format!("release _{} except {}", local.0, place(at));
        }
        Statement::Push(at, value, _) => return format!("push {}, {}", place(at), operand(value)),
        Statement::Set(at, value) => return format!("set {}, {}", place(at), operand(value)),
        Statement::Clear(at, _) => return format!("clear {}", place(at)),
        Statement::Swap(a, b) => return format!("swap {}, {}", place(a), place(b)),
    };
    let value = match rvalue {
        Rvalue::Use(a) => operand(a),
        Rvalue::Binary(op, _, a, b, _) => format!("{} {}, {}", binary(*op), operand(a), operand(b)),
        Rvalue::Aggregate(kind, ops) => aggregate(kind, ops),
        Rvalue::Closure(name, env) => format!("closure {name}({})", operand(env)),
        Rvalue::Global(key) => format!("global {key}"),
        Rvalue::Included(bytes) => format!("included {} bytes", bytes.len()),
        Rvalue::ParseInt(a) => format!("parse_i64 {}", operand(a)),
        Rvalue::ParseFloat(a) => format!("parse_f64 {}", operand(a)),
        Rvalue::FromUtf8(a) => format!("string_from_utf8 {}", operand(a)),
        Rvalue::Box(a, table) => match table.split_once(" as ") {
            Some((via, to)) => format!("box {} as {to} via {via}", operand(a)),
            None => format!("box {} as {table}", operand(a)),
        },
        Rvalue::Upcast(a, to) => format!("upcast {} as {to}", operand(a)),
        Rvalue::Holds(a, t) => format!("holds {} {}", operand(a), ty(t)),
        Rvalue::Slice(s, from, to, _) => {
            format!("slice {}, {}, {}", operand(s), operand(from), operand(to))
        }
        Rvalue::Bytes(a) => format!("bytes {}", operand(a)),
        Rvalue::FromBytes(a) => format!("from_bytes {}", operand(a)),
        Rvalue::HashKey(word) => format!("hash_key {word}"),
        Rvalue::RefNew(a, _) => format!("ref_new {}", operand(a)),
        Rvalue::Format(a, of, spec) => format!("format {} as {}, {spec:?}", operand(a), ty(of)),
        Rvalue::RefGet(a) => format!("ref_get {}", operand(a)),
        Rvalue::WeakNew(a) => format!("weak_new {}", operand(a)),
        Rvalue::WeakGet(a) => format!("weak_get {}", operand(a)),
        Rvalue::HashChunk(s, i) => format!("hash_chunk {}, {}", operand(s), operand(i)),
        Rvalue::CharOf(a) => format!("char {}", operand(a)),
        Rvalue::Address(a) => format!("address {}", operand(a)),
        Rvalue::ViewOf(p, n, _) => format!("view {}, {}", operand(p), operand(n)),
        Rvalue::ViewArray(a) => format!("view_array {}", operand(a)),
        Rvalue::CopyFrom(v, a, ..) => format!("copy_from {}, {}", operand(v), operand(a)),
        Rvalue::ToFloat(a, float) => format!("cast {} as {}", operand(a), float.name()),
        Rvalue::Same(a, b) => format!("same {}, {}", operand(a), operand(b)),
        Rvalue::Repeat(value, count, _) => format!("[{}; {}]", operand(value), operand(count)),
        Rvalue::Len(of) => format!("len {}", place(of)),
        Rvalue::Concat(a, b) => format!("concat {}, {}", operand(a), operand(b)),
        Rvalue::Text(of, _) => format!("text {}", operand(of)),
        Rvalue::Debug(of, ..) => format!("debug {}", operand(of)),
        Rvalue::Pop(of, _, _) => format!("pop {}", place(of)),
        Rvalue::Number(op, _, ops, _) => {
            let ops: Vec<String> = ops.iter().map(operand).collect();
            format!("{} {}", number(op), ops.join(", "))
        }
        Rvalue::Cast(a, to) => format!("cast {} as {}", operand(a), to.name()),
        Rvalue::Unary(op, _, a, _) => {
            let op = match op {
                UnOp::Neg => "neg",
                UnOp::Not => "not",
                UnOp::BitNot => "bitnot",
            };
            format!("{op} {}", operand(a))
        }
    };
    format!("{} = {value}", place(target))
}

/// A number method as it is called: `truncate<u8>`, `wrapping_add`.
fn number(op: &super::NumberOp) -> String {
    use super::{Conversion, NumberOp};
    let with = |prefix: &str, o: &BinOp| format!("{prefix}_{}", binary(*o));
    match op {
        NumberOp::Convert(how, to) => {
            let name = match how {
                Conversion::TryInto => "try_into",
                Conversion::Truncate => "truncate",
                Conversion::Saturate => "saturate",
                Conversion::Round => "round",
                Conversion::Floor => "floor",
                Conversion::Ceil => "ceil",
            };
            format!("{name}<{}>", ty(to))
        }
        NumberOp::Wrapping(o) => with("wrapping", o),
        NumberOp::Checked(o) => with("checked", o),
        NumberOp::Saturating(o) => with("saturating", o),
        NumberOp::Rotate(true) => "rotate_left".into(),
        NumberOp::Rotate(false) => "rotate_right".into(),
        NumberOp::CountOnes => "count_ones".into(),
        NumberOp::LeadingZeros => "leading_zeros".into(),
        NumberOp::TrailingZeros => "trailing_zeros".into(),
        NumberOp::ToBits => "to_bits".into(),
        NumberOp::FromBits(float) => format!("{}.from_bits", float.name()),
        NumberOp::Float(name, float) => format!("$float.{name}<{}>", float.name()),
    }
}

fn binary(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Rem => "rem",
        BinOp::Eq => "eq",
        BinOp::Ne => "ne",
        BinOp::Lt => "lt",
        BinOp::Le => "le",
        BinOp::Gt => "gt",
        BinOp::Ge => "ge",
        BinOp::BitAnd => "bitand",
        BinOp::BitOr => "bitor",
        BinOp::BitXor => "bitxor",
        BinOp::Shl => "shl",
        BinOp::Shr => "shr",
    }
}

fn operand(operand: &Operand) -> String {
    match operand {
        Operand::Place(p) => place(p),
        Operand::Move(l) => format!("move _{}", l.0),
        Operand::Const(c) => match c {
            Const::Int(n, _) => format!("const {n}"),
            Const::Bool(b) => format!("const {b}"),
            Const::Unit => "const ()".into(),
            Const::Str(s) => format!("const {s:?}"),
            Const::Char(c) => format!("const {}", super::interp_debug::quote_char(*c)),
            Const::Fn(name) => format!("const {name}"),
            Const::Null => "const null".into(),
            Const::Float(x, float) => {
                format!("const {}", super::interp_text::float_text(*x, *float))
            }
        },
    }
}

fn terminator(terminator: &Terminator) -> String {
    match terminator {
        Terminator::Goto(b) => format!("goto bb{}", b.0),
        Terminator::Resume => "resume".into(),
        Terminator::Tick { next } => format!("tick -> bb{}", next.0),
        Terminator::Catch { scope, next } => format!("catch _{} -> bb{}", scope.0, next.0),
        Terminator::Panic(message) => format!("panic {}", operand(message)),
        Terminator::Branch { cond, then, else_ } => {
            format!("branch {} -> bb{}, bb{}", operand(cond), then.0, else_.0)
        }
        Terminator::Call {
            callee,
            args,
            dest,
            next,
            mutable,
        } => {
            let name = match callee {
                Callee::Fn(key) => key.clone(),
                Callee::Own { name, .. } => format!("own {name}"),
                Callee::Print { newline, stderr } => {
                    let e = if *stderr { "e" } else { "" };
                    let ln = if *newline { "ln" } else { "" };
                    format!("Console.{e}print{ln}")
                }
                Callee::Value(at) => place(at),
                Callee::Runtime(op, _) => op.name(),
                Callee::Extern { key, .. } => format!("c.{key}"),
                Callee::Dynamic(method, _) => {
                    // The receiver before the method, as it was written.
                    let lent = if mutable.contains(&0) { "mut " } else { "" };
                    let receiver = args.first().map(operand).unwrap_or_default();
                    let rest: Vec<String> = (args.iter().enumerate().skip(1))
                        .map(|(i, a)| {
                            let lent = if mutable.contains(&(i as u32)) {
                                "mut "
                            } else {
                                ""
                            };
                            format!("{lent}{}", operand(a))
                        })
                        .collect();
                    return format!(
                        "_{} = call dyn {lent}{receiver}.{method}({}) -> bb{}",
                        dest.0,
                        rest.join(", "),
                        next.0
                    );
                }
            };
            let args: Vec<String> = (args.iter().enumerate())
                .map(|(i, a)| {
                    let lent = if mutable.contains(&(i as u32)) {
                        "mut "
                    } else {
                        ""
                    };
                    format!("{lent}{}", operand(a))
                })
                .collect();
            format!(
                "_{} = call {name}({}) -> bb{}",
                dest.0,
                args.join(", "),
                next.0
            )
        }
        Terminator::SwitchVariant {
            place: of,
            targets,
            otherwise,
        } => {
            let arms: Vec<String> = targets
                .iter()
                .map(|(_, name, b)| format!("{name}: bb{}", b.0))
                .collect();
            format!(
                "switch variant {} -> [{}], otherwise bb{}",
                place(of),
                arms.join(", "),
                otherwise.0
            )
        }
        Terminator::Return => "return".into(),
        Terminator::Unreachable => "unreachable".into(),
    }
}

#[cfg(test)]
#[path = "print_tests.rs"]
mod tests;
