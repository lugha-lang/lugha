//! Running MIR: one block at a time, calls on a stack of frames kept on
//! the heap, so a program recursing deeply stops with a stack overflow as
//! a compiled one does instead of overflowing the interpreter's own stack.

use std::io::Write;

use super::{
    BinOp, Body, Callee, Const, IntTy, Local, Operand, Rvalue, Statement, Terminator, Ty, UnOp,
};

/// How many frames may be live at once: past this, a stack overflow.
const MAX_FRAMES: usize = 200_000;

/// How many statements and terminators a run may take before it is given
/// up as too long for an interpreter.
const MAX_STEPS: u64 = 20_000_000;

/// Why a run ended without `main` returning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// The program panicked: a compiled one exits with 101.
    Panic(String),
    /// It ran longer than the interpreter allows.
    TooLong,
}

/// A value held by a local.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Unset,
    Int(i128),
    Bool(bool),
    Unit,
    Str(String),
    Console,
}

/// A call in progress.
struct Frame<'a> {
    body: &'a Body,
    locals: Vec<Value>,
    block: usize,
    /// Where the value of the call this frame is waiting on goes.
    waiting: Option<Local>,
}

/// Runs `main` from `bodies`, printing to `out`, and gives the exit code a
/// compiled program would have.
///
/// # Errors
///
/// [`Stop::Panic`] where a compiled program panics; [`Stop::TooLong`] when
/// the run takes too many steps.
pub fn run(bodies: &[Body], out: &mut dyn Write) -> Result<i32, Stop> {
    let main = find(bodies, "main");
    let mut args = Vec::new();
    if main.params == 1 {
        args.push(Value::Console);
    }
    let mut stack = vec![frame(main, args)];
    let mut steps = 0u64;
    loop {
        let top = stack
            .last_mut()
            .expect("main's frame is there until it returns");
        let body: &Body = top.body;
        let block = &body.blocks[top.block];
        steps += block.statements.len() as u64 + 1;
        if steps > MAX_STEPS {
            return Err(Stop::TooLong);
        }
        for Statement::Assign(local, rvalue) in &block.statements {
            let value = evaluate(top, rvalue)?;
            top.locals[local.0 as usize] = value;
        }
        match &block.terminator {
            Terminator::Goto(b) => top.block = b.0 as usize,
            Terminator::Branch { cond, then, else_ } => {
                top.block = match read(top, cond) {
                    Value::Bool(true) => then.0 as usize,
                    _ => else_.0 as usize,
                };
            }
            Terminator::Call {
                callee,
                args,
                dest,
                next,
            } => {
                let args: Vec<Value> = args.iter().map(|a| read(top, a)).collect();
                top.block = next.0 as usize;
                match callee {
                    Callee::Print { newline } => {
                        print(out, &args[1], *newline);
                        top.locals[dest.0 as usize] = Value::Unit;
                    }
                    Callee::Fn(key) => {
                        top.waiting = Some(*dest);
                        if stack.len() >= MAX_FRAMES {
                            return Err(Stop::Panic("stack overflow".to_string()));
                        }
                        stack.push(frame(find(bodies, key), args));
                    }
                }
            }
            Terminator::Return => {
                let done = stack.pop().expect("a frame returns only while live");
                let value = done.locals[0].clone();
                match stack.last_mut() {
                    Some(caller) => {
                        let dest = caller.waiting.take().expect("a caller waits on its call");
                        caller.locals[dest.0 as usize] = value;
                    }
                    None => {
                        return Ok(match value {
                            // A process's exit status is the low byte of what `main` returns.
                            Value::Int(code) => (code & 0xff) as i32,
                            _ => 0,
                        });
                    }
                }
            }
        }
    }
}

/// The body named `key`; lowering lowers every function a body calls.
fn find<'a>(bodies: &'a [Body], key: &str) -> &'a Body {
    bodies
        .iter()
        .find(|b| b.name == key)
        .expect("lowering lowers every function a body calls")
}

/// A new frame for `body`, its parameters set to `args`.
fn frame(body: &Body, args: Vec<Value>) -> Frame<'_> {
    let mut locals = vec![Value::Unset; body.locals.len()];
    for (i, arg) in args.into_iter().enumerate() {
        locals[i + 1] = arg;
    }
    Frame {
        body,
        locals,
        block: 0,
        waiting: None,
    }
}

/// Prints `value` as `Display` shows it.
fn print(out: &mut dyn Write, value: &Value, newline: bool) {
    let text = match value {
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Str(s) => s.clone(),
        other => unreachable!("lowering prints only integers, bools and literals, not {other:?}"),
    };
    // The output is the tests' buffer: a failed write shows as a mismatch.
    let _ = if newline {
        writeln!(out, "{text}")
    } else {
        write!(out, "{text}")
    };
}

/// An operand's value.
fn read(frame: &Frame, operand: &Operand) -> Value {
    match operand {
        Operand::Local(l) => frame.locals[l.0 as usize].clone(),
        Operand::Const(c) => match c {
            Const::Int(n, _) => Value::Int(*n),
            Const::Bool(b) => Value::Bool(*b),
            Const::Unit => Value::Unit,
            Const::Str(s) => Value::Str(s.clone()),
        },
    }
}

/// An integer operand's type.
fn int_ty(frame: &Frame, operand: &Operand) -> IntTy {
    let ty = match operand {
        Operand::Local(l) => frame.body.locals[l.0 as usize].ty,
        Operand::Const(Const::Int(_, ty)) => Ty::Int(*ty),
        Operand::Const(_) => Ty::Bool,
    };
    match ty {
        Ty::Int(int) => int,
        other => unreachable!("the checker gives arithmetic integer operands, not {other:?}"),
    }
}

/// An rvalue's value, or the panic it causes.
fn evaluate(frame: &Frame, rvalue: &Rvalue) -> Result<Value, Stop> {
    let overflow = || Stop::Panic("integer overflow".to_string());
    match rvalue {
        // The checker allows only casts that keep the value.
        Rvalue::Use(a) | Rvalue::Cast(a, _) => Ok(read(frame, a)),
        Rvalue::Unary(UnOp::Not, a) => match read(frame, a) {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => unreachable!("`!` takes a bool, not {other:?}"),
        },
        Rvalue::Unary(UnOp::Neg, a) => {
            let ty = int_ty(frame, a);
            let Value::Int(n) = read(frame, a) else {
                unreachable!("`-` takes an integer")
            };
            fit(-n, ty).ok_or_else(overflow)
        }
        Rvalue::Binary(op, a, b) => {
            let (x, y) = (read(frame, a), read(frame, b));
            if let (Value::Bool(x), Value::Bool(y)) = (&x, &y) {
                return Ok(Value::Bool(match op {
                    BinOp::Eq => x == y,
                    BinOp::Ne => x != y,
                    _ => unreachable!("the checker allows only `==` and `!=` on bools"),
                }));
            }
            let (Value::Int(x), Value::Int(y)) = (&x, &y) else {
                unreachable!("binary operands are integers or bools, not {x:?} and {y:?}")
            };
            let (x, y) = (*x, *y);
            let ty = int_ty(frame, a);
            let arithmetic = match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x.checked_mul(y).ok_or_else(overflow)?,
                BinOp::Div | BinOp::Rem => {
                    if y == 0 {
                        return Err(Stop::Panic("division by zero".to_string()));
                    }
                    // `MIN / -1` and `MIN % -1` panic as overflow, as compiled code does.
                    if ty.signed && x == ty.min() && y == -1 {
                        return Err(overflow());
                    }
                    if *op == BinOp::Div { x / y } else { x % y }
                }
                BinOp::Eq => return Ok(Value::Bool(x == y)),
                BinOp::Ne => return Ok(Value::Bool(x != y)),
                BinOp::Lt => return Ok(Value::Bool(x < y)),
                BinOp::Le => return Ok(Value::Bool(x <= y)),
                BinOp::Gt => return Ok(Value::Bool(x > y)),
                BinOp::Ge => return Ok(Value::Bool(x >= y)),
            };
            fit(arithmetic, ty).ok_or_else(overflow)
        }
    }
}

/// `n` if it fits `ty`.
fn fit(n: i128, ty: IntTy) -> Option<Value> {
    (ty.min()..=ty.max()).contains(&n).then_some(Value::Int(n))
}

#[cfg(test)]
mod tests {
    use crate::mir::test_util::ran;

    fn prints(src: &str) -> String {
        let (out, code) = ran(src);
        assert_eq!(code, 0, "{src}");
        out
    }

    #[test]
    fn a_loop_sums() {
        let src = "fun sum_to(n: i64): i64 { let mut i = 0; let mut s = 0; \
                   while i < n { s += i; i += 1; } s }\n\
                   fun main(console: Console) { console.println(sum_to(10)); }";
        assert_eq!(prints(src), "45\n");
    }

    #[test]
    fn recursion_returns_through_frames() {
        let src = "fun fib(n: i64): i64 = if n < 2 { n } else { fib(n - 1) + fib(n - 2) };\n\
                   fun main(console: Console) { console.println(fib(15)); }";
        assert_eq!(prints(src), "610\n");
    }

    #[test]
    fn break_gives_a_loop_its_value() {
        let src = "fun main(console: Console) { let mut i = 0; \
                   let x = loop { i += 3; if i > 10 { break i * 2; } }; console.println(x); }";
        assert_eq!(prints(src), "24\n");
    }

    #[test]
    fn a_labelled_continue_goes_to_the_outer_loop() {
        let src = "fun main(console: Console) { let mut i = 0; let mut n = 0; \
                   outer: while i < 3 { i += 1; let mut j = 0; \
                   while true { j += 1; if j > 2 { continue outer; } n += 1; } } \
                   console.println(n); }";
        assert_eq!(prints(src), "6\n");
    }

    #[test]
    fn and_skips_its_right_side() {
        let src = "fun loud(console: Console): bool { console.println(\"called\"); true }\n\
                   fun main(console: Console) { \
                   console.println(false && loud(console)); \
                   console.println(true && loud(console)); \
                   console.println(true || loud(console)); }";
        assert_eq!(prints(src), "false\ncalled\ntrue\ntrue\n");
    }

    #[test]
    fn overflow_at_a_narrow_width_panics() {
        let src = "fun main(console: Console) { let mut x: i8 = 120; \
                   while true { x += 1; console.println(x); } }";
        let (out, code) = ran(src);
        assert_eq!(out, "121\n122\n123\n124\n125\n126\n127\n");
        assert_eq!(code, 101);
    }

    #[test]
    fn division_by_zero_and_min_over_minus_one_panic() {
        let zero = "fun d(a: i64, b: i64): i64 = a / b;\n\
                    fun main(console: Console) { console.println(d(1, 0)); }";
        assert_eq!(ran(zero), (String::new(), 101));
        let min = "fun r(a: i32, b: i32): i32 = a % b;\n\
                   fun main(console: Console) { console.println(r(-2147483648, -1)); }";
        assert_eq!(ran(min), (String::new(), 101));
    }

    #[test]
    fn print_shows_each_kind_and_main_returns_the_exit_code() {
        let src = "fun main(console: Console): i32 { let b: u8 = 255; \
                   console.print(b); console.print(\" \"); console.print(-5); \
                   console.println(true); 3 }";
        assert_eq!(ran(src), ("255 -5true\n".to_string(), 3));
    }

    #[test]
    fn endless_recursion_overflows_the_stack() {
        let src = "fun down(n: i64): i64 = down(n + 1) + 1;\n\
                   fun main(console: Console) { console.println(down(0)); }";
        assert_eq!(ran(src), (String::new(), 101));
    }

    #[test]
    fn a_range_counts_up_to_its_end() {
        let src = "fun main(console: Console) { let mut s = 0; \
                   for i in 0..5 { s += i; } console.println(s); }";
        assert_eq!(prints(src), "10\n");
    }

    #[test]
    fn an_inclusive_range_stops_at_the_types_maximum() {
        let src = "fun main(console: Console) { let mut n = 0; let top: u8 = 255; \
                   for b in 0..=top { n += 1; console.print(b); console.print(\" \"); } \
                   console.println(n); }";
        let out = prints(src);
        assert!(out.starts_with("0 1 2 "), "{out}");
        assert!(out.ends_with("254 255 256\n"), "{out}");
    }

    #[test]
    fn an_empty_range_never_runs_its_body() {
        let src = "fun main(console: Console) { for i in 5..2 { console.println(i); } \
                   console.println(\"done\"); }";
        assert_eq!(prints(src), "done\n");
    }

    #[test]
    fn continue_and_break_in_a_range_and_a_labelled_continue_from_inside() {
        let src = "fun main(console: Console) { \
                   for i in 0..10 { if i % 2 == 0 { continue; } if i > 6 { break; } console.print(i); } \
                   console.println(\"\"); \
                   outer: for i in 0..3 { let mut j = 0; \
                   while true { j += 1; if j > i { continue outer; } console.print(j); } } \
                   console.println(\"\"); }";
        assert_eq!(prints(src), "135\n112\n");
    }

    #[test]
    fn a_ranges_end_is_evaluated_once() {
        let src = "fun three(console: Console): i64 { console.println(\"end\"); 3 }\n\
                   fun main(console: Console) { for i in 0..three(console) { console.println(i); } }";
        assert_eq!(prints(src), "end\n0\n1\n2\n");
    }

    #[test]
    fn widening_casts_keep_values() {
        let src = "fun main(console: Console) { let a: i8 = -100; let b: u8 = 200; \
                   let c: u32 = 4000000000; \
                   console.println(a as i64); console.println(b as u16); console.println(c as i64); \
                   console.println(b as i32 * 300); }";
        assert_eq!(prints(src), "-100\n200\n4000000000\n60000\n");
    }
}
