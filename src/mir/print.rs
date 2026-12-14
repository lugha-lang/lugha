//! The MIR as `--emit=mir` prints it: each body's signature, its locals,
//! then one line per block.

use super::{BinOp, Body, Callee, Const, Operand, Rvalue, Statement, Terminator, Ty, UnOp};

/// Every body, in order, separated by blank lines.
pub fn print(bodies: &[Body]) -> String {
    bodies.iter().map(body).collect::<Vec<_>>().join("\n")
}

fn body(body: &Body) -> String {
    let mut out = String::new();
    let params: Vec<String> = (1..=body.params as usize)
        .map(|i| format!("_{i}: {}", ty(body.locals[i].ty)))
        .collect();
    // Written as Lugha writes a signature: no type for one returning `()`.
    let ret = match body.locals[0].ty {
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
        out.push_str(&format!("  let _{i}: {}", ty(local.ty)));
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

fn ty(ty: Ty) -> String {
    match ty {
        Ty::Int(int) => int.name(),
        Ty::Bool => "bool".into(),
        Ty::Unit => "()".into(),
        Ty::Str => "string".into(),
        Ty::Console => "Console".into(),
    }
}

fn statement(statement: &Statement) -> String {
    let Statement::Assign(local, rvalue) = statement;
    let value = match rvalue {
        Rvalue::Use(a) => operand(a),
        Rvalue::Binary(op, a, b) => format!("{} {}, {}", binary(*op), operand(a), operand(b)),
        Rvalue::Unary(op, a) => {
            let op = match op {
                UnOp::Neg => "neg",
                UnOp::Not => "not",
            };
            format!("{op} {}", operand(a))
        }
    };
    format!("_{} = {value}", local.0)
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
        Operand::Local(l) => format!("_{}", l.0),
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
        Terminator::Return => "return".into(),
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
}
