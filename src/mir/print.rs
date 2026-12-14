//! The MIR as `--emit=mir` prints it: each body's signature, its locals,
//! then one line per block.

use super::{
    Aggregate, BinOp, Body, Callee, Const, Operand, Place, Projection, Rvalue, Statement,
    Terminator, Ty, UnOp,
};

/// Every body, in order, separated by blank lines.
pub fn print(bodies: &[Body]) -> String {
    bodies.iter().map(body).collect::<Vec<_>>().join("\n")
}

fn body(body: &Body) -> String {
    let mut out = String::new();
    let params: Vec<String> = (1..=body.params as usize)
        .map(|i| format!("_{i}: {}", ty(&body.locals[i].ty)))
        .collect();
    // Written as Lugha writes a signature: no type for one returning `()`.
    let ret = match &body.locals[0].ty {
        Ty::Unit => String::new(),
        other => format!(": {}", ty(other)),
    };
    out.push_str(&format!("fn {}({}){ret}\n", body.name, params.join(", ")));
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
        out.push_str(&format!("bb{i}: {}\n", parts.join("; ")));
    }
    out
}

fn ty(ty: &Ty) -> String {
    match ty {
        Ty::Int(int) => int.name(),
        Ty::Bool => "bool".into(),
        Ty::Unit => "()".into(),
        Ty::Str => "string".into(),
        Ty::Console => "Console".into(),
        Ty::Struct(name) | Ty::Enum(name) => name.clone(),
        Ty::Option(inner) => format!("Option<{}>", self::ty(inner)),
        Ty::Array(inner) => format!("{}[]", self::ty(inner)),
    }
}

fn place(place: &Place) -> String {
    let mut out = format!("_{}", place.local.0);
    for step in &place.projection {
        match step {
            Projection::Field { name, .. } => out.push_str(&format!(".{name}")),
            Projection::Index(l) => out.push_str(&format!("[_{}]", l.0)),
            Projection::Payload { variant, index } => out.push_str(&format!(".{variant}.{index}")),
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
    }
}

fn statement(statement: &Statement) -> String {
    let Statement::Assign(target, rvalue) = statement;
    let value = match rvalue {
        Rvalue::Use(a) => operand(a),
        Rvalue::Binary(op, _, a, b) => format!("{} {}, {}", binary(*op), operand(a), operand(b)),
        Rvalue::Aggregate(kind, ops) => aggregate(kind, ops),
        Rvalue::Repeat(value, count) => format!("[{}; {}]", operand(value), operand(count)),
        Rvalue::Len(of) => format!("len {}", place(of)),
        Rvalue::Cast(a, to) => format!("cast {} as {}", operand(a), to.name()),
        Rvalue::Unary(op, _, a) => {
            let op = match op {
                UnOp::Neg => "neg",
                UnOp::Not => "not",
            };
            format!("{op} {}", operand(a))
        }
    };
    format!("{} = {value}", place(target))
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
    }
}

fn operand(operand: &Operand) -> String {
    match operand {
        Operand::Place(p) => place(p),
        Operand::Const(c) => match c {
            Const::Int(n, _) => format!("const {n}"),
            Const::Bool(b) => format!("const {b}"),
            Const::Unit => "const ()".into(),
            Const::Str(s) => format!("const {s:?}"),
        },
    }
}

fn terminator(terminator: &Terminator) -> String {
    match terminator {
        Terminator::Goto(b) => format!("goto bb{}", b.0),
        Terminator::Branch { cond, then, else_ } => {
            format!("branch {} -> bb{}, bb{}", operand(cond), then.0, else_.0)
        }
        Terminator::Call {
            callee,
            args,
            dest,
            next,
        } => {
            let name = match callee {
                Callee::Fn(key) => key.as_str(),
                Callee::Print { newline: true } => "Console.println",
                Callee::Print { newline: false } => "Console.print",
            };
            let args: Vec<String> = args.iter().map(operand).collect();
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
mod tests {
    use crate::mir::test_util::bodies;

    #[test]
    fn a_loop_and_a_call_print_as_blocks() {
        let src = "fun sum_to(n: i64): i64 {\n    let mut i = 0;\n    let mut s = 0;\n    \
                   while i < n { s += i; i += 1; }\n    s\n}\n\
                   fun main(console: Console) { console.println(sum_to(10)); }\n";
        let expected = "\
fn main(_1: Console)
  let _2: i64
  let _3: ()
bb0: _2 = call sum_to(const 10) -> bb1
bb1: _3 = call Console.println(_1, _2) -> bb2
bb2: _0 = const (); return

fn sum_to(_1: i64): i64
  let _2: i64  // i
  let _3: i64  // s
  let _4: bool
bb0: _2 = const 0; _3 = const 0; goto bb1
bb1: _4 = lt _2, _1; branch _4 -> bb2, bb3
bb2: _3 = add _3, _2; _2 = add _2, const 1; goto bb1
bb3: _0 = _3; return
";
        assert_eq!(crate::mir::print(&bodies(src)), expected);
    }

    #[test]
    fn a_range_loop_has_a_step_block_and_casts_print() {
        let src = "fun main(console: Console) {\n    let last: i32 = 3;\n    let mut total: i64 = 0;\n    \
                   for i in 0..=last {\n        total += (i * i) as i64;\n    }\n    \
                   console.println(total);\n}\n";
        let expected = "\
fn main(_1: Console)
  let _2: i32  // last
  let _3: i64  // total
  let _4: i32
  let _5: i32
  let _6: bool
  let _7: i32  // i
  let _8: i32
  let _9: i64
  let _10: bool
  let _11: ()
bb0: _2 = const 3; _3 = const 0; _4 = const 0; _5 = _2; goto bb1
bb1: _6 = le _4, _5; branch _6 -> bb2, bb3
bb2: _7 = _4; _8 = mul _7, _7; _9 = cast _8 as i64; _3 = add _3, _9; goto bb4
bb3: _11 = call Console.println(_1, _3) -> bb5
bb4: _10 = eq _4, _5; branch _10 -> bb3, bb6
bb5: _0 = const (); return
bb6: _4 = add _4, const 1; goto bb1
";
        assert_eq!(crate::mir::print(&bodies(src)), expected);
    }

    #[test]
    fn data_and_patterns_print_with_places_and_switches() {
        let src = "enum Shape { Square(i64), Rect(i64, i64) }\nstruct Box { shape: Shape, count: i64 }\n\nfun area(s: Shape): i64 = match s {\n    .Square(n) => n * n,\n    .Rect(w, h) => w * h,\n};\n\nfun main(console: Console) {\n    let boxes = [Box { shape: Shape.Square(3), count: 2 }, Box { shape: Shape.Rect(2, 5), count: 1 }];\n    let mut total = 0;\n    for b of boxes { total += area(b.shape) * b.count; }\n    console.println(total);\n}\n";
        let expected = "\
fn main(_1: Console)
  let _2: Shape
  let _3: Box
  let _4: Shape
  let _5: Box
  let _6: Box[]
  let _7: Box[]  // boxes
  let _8: i64  // total
  let _9: Box[]
  let _10: i64
  let _11: i64
  let _12: bool
  let _13: Box  // b
  let _14: i64
  let _15: i64
  let _16: ()
bb0: _2 = Shape.Square(const 3); _3 = Box { shape: _2, count: const 2 }; _4 = Shape.Rect(const 2, const 5); _5 = Box { shape: _4, count: const 1 }; _6 = [_3, _5]; _7 = _6; _8 = const 0; _9 = _7; _10 = len _9; _11 = const 0; goto bb1
bb1: _12 = lt _11, _10; branch _12 -> bb2, bb3
bb2: _13 = _9[_11]; _14 = call area(_13.shape) -> bb4
bb3: _16 = call Console.println(_1, _8) -> bb5
bb4: _15 = mul _14, _13.count; _8 = add _8, _15; goto bb6
bb5: _0 = const (); return
bb6: _11 = add _11, const 1; goto bb1

fn area(_1: Shape): i64
  let _2: i64
  let _3: i64  // n
  let _4: i64
  let _5: i64  // w
  let _6: i64  // h
  let _7: i64
bb0: switch variant _1 -> [Square: bb1], otherwise bb2
bb1: _3 = _1.Square.0; _4 = mul _3, _3; _2 = _4; goto bb3
bb2: switch variant _1 -> [Rect: bb4], otherwise bb5
bb3: _0 = _2; return
bb4: _5 = _1.Rect.0; _6 = _1.Rect.1; _7 = mul _5, _6; _2 = _7; goto bb3
bb5: unreachable
";
        assert_eq!(crate::mir::print(&bodies(src)), expected);
    }
}
