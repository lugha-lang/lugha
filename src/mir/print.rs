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
        Ty::Unit => "()".into(),
        Ty::Float(float) => float.name().into(),
        Ty::Str => "string".into(),
        Ty::Console => "Console".into(),
        Ty::Struct(name) | Ty::Enum(name) => name.clone(),
        Ty::Option(inner) => format!("Option<{}>", self::ty(inner)),
        Ty::Array(inner) if matches!(**inner, Ty::Fun(..)) => format!("({})[]", self::ty(inner)),
        Ty::Array(inner) => format!("{}[]", self::ty(inner)),
        Ty::Env(Some(name)) => format!("env {name}"),
        Ty::Env(None) => "env".to_string(),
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
            Projection::Index(l) => out.push_str(&format!("[_{}]", l.0)),
            Projection::Payload { variant, index, .. } => {
                out.push_str(&format!(".{variant}.{index}"));
            }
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
        Statement::Push(at, value) => return format!("push {}, {}", place(at), operand(value)),
        Statement::Clear(at) => return format!("clear {}", place(at)),
        Statement::Swap(a, b) => return format!("swap {}, {}", place(a), place(b)),
    };
    let value = match rvalue {
        Rvalue::Use(a) => operand(a),
        Rvalue::Binary(op, _, a, b) => format!("{} {}, {}", binary(*op), operand(a), operand(b)),
        Rvalue::Aggregate(kind, ops) => aggregate(kind, ops),
        Rvalue::Closure(name, env) => format!("closure {name}({})", operand(env)),
        Rvalue::Global(key) => format!("global {key}"),
        Rvalue::ParseInt(a) => format!("parse_i64 {}", operand(a)),
        Rvalue::FromUtf8(a) => format!("string_from_utf8 {}", operand(a)),
        Rvalue::Repeat(value, count) => format!("[{}; {}]", operand(value), operand(count)),
        Rvalue::Len(of) => format!("len {}", place(of)),
        Rvalue::Concat(a, b) => format!("concat {}, {}", operand(a), operand(b)),
        Rvalue::Text(of, _) => format!("text {}", operand(of)),
        Rvalue::Debug(of, ..) => format!("debug {}", operand(of)),
        Rvalue::Pop(of, _) => format!("pop {}", place(of)),
        Rvalue::Number(op, _, ops) => {
            let ops: Vec<String> = ops.iter().map(operand).collect();
            format!("{} {}", number(op), ops.join(", "))
        }
        Rvalue::Cast(a, to) => format!("cast {} as {}", operand(a), to.name()),
        Rvalue::Unary(op, _, a) => {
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
            Const::Fn(name) => format!("const {name}"),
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
                Callee::Print { newline: true } => "Console.println".into(),
                Callee::Print { newline: false } => "Console.print".into(),
                Callee::Value(at) => place(at),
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
mod tests {
    use crate::mir::test_util::bodies;

    #[test]
    fn a_loop_and_a_call_print_as_blocks() {
        let src = "fun sum_to(n: i64): i64 {\n    let mut i = 0;\n    let mut s = 0;\n    \
                   while i < n { s += i; i += 1; }\n    s\n}\n\
                   fun main(console: Console) { console.println(sum_to(10)); }\n";
        let expected = "\
fun main(_1: Console)
  let _2: i64
  let _3: ()
bb0: _2 = call sum_to(const 10) -> bb1
bb1: _3 = call Console.println(_1, _2) -> bb2
bb2: _0 = const (); return

fun sum_to(_1: i64): i64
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
fun main(_1: Console)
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
fun main(_1: Console)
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
bb0: _2 = Shape.Square(const 3); _3 = Box { shape: _2, count: const 2 }; _4 = Shape.Rect(const 2, const 5); _5 = Box { shape: _4, count: const 1 }; _6 = [_3, _5]; _7 = move _6; _8 = const 0; _9 = move _7; _10 = len _9; _11 = const 0; goto bb1
bb1: _12 = lt _11, _10; branch _12 -> bb2, bb3
bb2 (unwind bb7): _13 = _9[_11]; _14 = call area(_13.shape) -> bb4
bb3: release _9; _16 = call Console.println(_1, _8) -> bb5
bb4 (unwind bb7): _15 = mul _14, _13.count; _8 = add _8, _15; goto bb6
bb5: _0 = const (); return
bb6 (unwind bb7): _11 = add _11, const 1; goto bb1
bb7: release _9; resume

fun area(_1: Shape): i64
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

    #[test]
    fn strings_and_floats_print_with_concat_and_text() {
        let src = "struct Item { name: string, price: f64 }\n\nfun label(i: Item): string = match i.name {\n    \"tea\" => \"hot\",\n    _ => \"cold\",\n};\n\nfun main(console: Console) {\n    let items = [Item { name: \"tea\", price: 2.5 }, Item { name: \"juice\", price: 1.25 }];\n    let mut total = 0.0;\n    let mut names = \"\";\n    for i of items {\n        total += i.price;\n        names += i.name;\n    }\n    console.println(\"{names} {names.len} {total} {label(items[1])}\");\n    console.println(\"ab\" < \"abc\");\n}\n";
        let expected = "\
fun main(_1: Console)
  let _2: Item
  let _3: Item
  let _4: Item[]
  let _5: Item[]  // items
  let _6: f64  // total
  let _7: string  // names
  let _8: Item[]
  let _9: i64
  let _10: i64
  let _11: bool
  let _12: Item  // i
  let _13: string
  let _14: i64
  let _15: string
  let _16: string
  let _17: string
  let _18: string
  let _19: string
  let _20: string
  let _21: i64
  let _22: string
  let _23: string
  let _24: ()
  let _25: bool
  let _26: ()
  let _27: string
bb0: _2 = Item { name: const \"tea\", price: const 2.5 }; _3 = Item { name: const \"juice\", price: const 1.25 }; _4 = [move _2, move _3]; _5 = move _4; _6 = const 0.0; _7 = const \"\"; retain _5; _8 = _5; _9 = len _8; _10 = const 0; goto bb1
bb1: _11 = lt _10, _9; branch _11 -> bb2, bb3
bb2 (unwind bb8): retain _8[_10]; _12 = _8[_10]; _6 = add _6, _12.price; _27 = concat _7, _12.name; release _7; release _12; _7 = move _27; goto bb4
bb3 (unwind bb9): release _8; _13 = concat _7, const \" \"; _14 = len _7; release _7; _15 = text _14; _16 = concat _13, _15; release _13; release _15; _17 = concat _16, const \" \"; release _16; _18 = text _6; _19 = concat _17, _18; release _17; release _18; _20 = concat _19, const \" \"; release _19; _21 = const 1; _22 = call label(_5[_21]) -> bb5
bb4 (unwind bb8): _10 = add _10, const 1; goto bb1
bb5 (unwind bb10): release _5; _23 = concat _20, _22; release _20; release _22; _24 = call Console.println(_1, _23) -> bb6
bb6: release _23; _25 = lt const \"ab\", const \"abc\"; _26 = call Console.println(_1, _25) -> bb7
bb7: _0 = const (); return
bb8: release _5; release _7; release _8; resume
bb9: release _5; release _20; resume
bb10: release _23; resume

fun label(_1: Item): string
  let _2: string
  let _3: bool
bb0: _3 = eq _1.name, const \"tea\"; branch _3 -> bb1, bb2
bb1: _2 = const \"hot\"; goto bb3
bb2: _2 = const \"cold\"; goto bb3
bb3: _0 = move _2; return
";
        assert_eq!(crate::mir::print(&bodies(src)), expected);
    }

    #[test]
    fn a_panic_unwinds_through_cleanup_blocks() {
        let src = "fun check(n: i64): i64 {\n    if n > 2 { panic(\"too big\"); }\n    n\n}\n\nfun main(console: Console) {\n    let names = [\"a\" + \"b\", \"c\"];\n    for i in 0..5 {\n        let label = names[0] + \"!\";\n        console.println(check(i));\n        console.println(label);\n    }\n}\n";
        let expected = "\
fun main(_1: Console)
  let _2: string
  let _3: string[]
  let _4: string[]  // names
  let _5: i64
  let _6: i64
  let _7: bool
  let _8: i64  // i
  let _9: i64
  let _10: string
  let _11: string  // label
  let _12: i64
  let _13: ()
  let _14: ()
bb0: _2 = concat const \"a\", const \"b\"; _3 = [move _2, const \"c\"]; _4 = move _3; _5 = const 0; _6 = const 5; goto bb1
bb1: _7 = lt _5, _6; branch _7 -> bb2, bb3
bb2 (unwind bb9): _8 = _5; _9 = const 0; _10 = concat _4[_9], const \"!\"; _11 = move _10; goto bb4
bb3: release _4; _0 = const (); return
bb4 (unwind bb10): _12 = call check(_8) -> bb5
bb5 (unwind bb10): _13 = call Console.println(_1, _12) -> bb6
bb6 (unwind bb10): _14 = call Console.println(_1, _11) -> bb7
bb7: release _11; goto bb8
bb8 (unwind bb9): _5 = add _5, const 1; goto bb1
bb9: release _4; resume
bb10: release _4; release _11; resume

fun check(_1: i64): i64
  let _2: bool
bb0: _2 = gt _1, const 2; branch _2 -> bb1, bb2
bb1: panic const \"too big\"
bb2: goto bb3
bb3: _0 = _1; return
";
        assert_eq!(crate::mir::print(&bodies(src)), expected);
    }
}
