//! Lowering the built-in functions a program calls by name, unless a local
//! of that name shadows them: `to_string`, the parsers, `string_from_utf8`,
//! `include_str`, `include_bytes`, `debug` and `swap`, and std's and the
//! prelude's `$float`, `$hash` and `$string.from_bytes`. Most have no body in the
//! MIR, each an rvalue, a constant or a statement; `parse_u64` calls the
//! prelude function it is written as.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{Const, NumberOp, Operand, Rvalue, Statement, Ty};
use crate::ast::{Expr, ExprKind};

impl Lowerer<'_> {
    /// `callee(args)` when it calls one of the built-in functions; `None`
    /// for anything else.
    pub fn builtin_call(&mut self, call: &Expr, callee: &Expr, args: &[Expr]) -> Option<Value> {
        if let Some(name) = crate::check::float_op(callee) {
            return Some(self.float_builtin(call, name, args));
        }
        // The prelude's `Hasher`: a word of the key, or eight bytes.
        match (crate::check::hash_op(callee), args) {
            (Some("key"), [i]) => {
                let word = u8::from(matches!(i.kind, ExprKind::Int(1)));
                let ty = Ty::Int(super::IntTy {
                    bits: 64,
                    signed: false,
                });
                return Some(Ok(Some(self.temp(ty, Rvalue::HashKey(word)))));
            }
            (Some("chunk"), [s, i]) => return Some(self.hash_chunk(call, s, i)),
            _ => {}
        }
        // Bytes the prelude built from strings, so already UTF-8.
        if crate::check::string_op(callee) == Some("from_bytes")
            && let [bytes] = args
        {
            return Some(self.builtin_rvalue(call, bytes, Rvalue::FromBytes));
        }
        let ExprKind::Name(name) = &callee.kind else {
            return None;
        };
        if self.named(name).is_some() || self.checked.callees.contains_key(&call.id) {
            return None;
        }
        match (name.as_str(), args) {
            ("to_string", [x]) => Some(self.text_of(x)),
            ("parse_i64", [s]) => {
                self.helper("parse_i64");
                Some(self.builtin_rvalue(call, s, Rvalue::ParseInt))
            }
            ("string_from_utf8", [b]) => {
                self.helper("string_from_utf8");
                Some(self.builtin_rvalue(call, b, Rvalue::FromUtf8))
            }
            ("parse_f64", [s]) => Some(self.builtin_rvalue(call, s, Rvalue::ParseFloat)),
            // Written in Lugha in the prelude, as codegen calls it.
            (_, [_]) if let Some(helper) = crate::check::prelude_helper(name) => {
                let key = format!("{}.{helper}", crate::modules::PRELUDE_PATH);
                self.funs.contains_key(&key).then_some(())?;
                Some(self.call_instance(call, key, Vec::new(), None, args))
            }
            ("debug", [x]) => Some(self.debug_print(call, x)),
            // The prelude's own `eprintln(text)`: a string to stderr.
            ("eprint" | "eprintln", [x]) => Some(self.stderr_print(x, name == "eprintln")),
            ("include_bytes", [_]) => {
                let included = self.checked.includes.get(&call.id)?;
                let byte = super::IntTy {
                    bits: 8,
                    signed: false,
                };
                let bytes = (included.bytes.iter())
                    .map(|b| Operand::Const(Const::Int(i128::from(*b), byte)))
                    .collect();
                let ty = Ty::Array(Box::new(Ty::Int(byte)));
                Some(Ok(Some(self.temp(
                    ty,
                    Rvalue::Aggregate(super::Aggregate::Array, bytes),
                ))))
            }
            ("include_str", [_]) => {
                let included = self.checked.includes.get(&call.id)?;
                // The checker read the file and found it UTF-8.
                let text = String::from_utf8_lossy(&included.bytes).into_owned();
                Some(Ok(Some(Operand::Const(Const::Str(text)))))
            }
            ("swap", [a, b]) => Some(self.swap(a, b)),
            ("read_line", []) => Some(self.raw_line(call)),
            _ => None,
        }
    }

    /// `to_string(x)`: a number's or `bool`'s text, the string itself, or
    /// an interface value's `show`.
    fn text_of(&mut self, x: &Expr) -> Value {
        // As its own type, not the `Display` it converts to.
        self.unconverted.insert(x.id);
        let text = self.own_text(x);
        self.unconverted.remove(&x.id);
        text
    }

    /// [`Self::text_of`], `x` lowered as its own type.
    fn own_text(&mut self, x: &Expr) -> Value {
        self.display_text(x, "`to_string` of")
    }

    /// `make(arg)`'s value, of the call's type, in a new local.
    /// Lists the prelude's Lugha helper for `intrinsic` among the bodies
    /// the program calls: the interpreter runs the rvalue itself, while a
    /// compiled program calls the helper, as codegen's does.
    fn helper(&mut self, intrinsic: &str) {
        let helper = crate::check::prelude_helper(intrinsic).expect("a prelude intrinsic");
        let key = format!("{}.{helper}", crate::modules::PRELUDE_PATH);
        if self.funs.contains_key(&key) {
            self.called.push((key, Vec::new()));
        }
    }

    fn builtin_rvalue(&mut self, call: &Expr, arg: &Expr, make: fn(Operand) -> Rvalue) -> Value {
        let ty = self.value_ty(call)?;
        let Some(value) = self.expr(arg)? else {
            return Ok(None);
        };
        Ok(Some(self.temp(ty, make(value))))
    }

    /// `$hash.chunk(s, i)`: up to eight of `s`'s bytes from `i`.
    fn hash_chunk(&mut self, call: &Expr, s: &Expr, i: &Expr) -> Value {
        let ty = self.value_ty(call)?;
        let Some(s) = self.expr(s)? else {
            return Ok(None);
        };
        let s = self.settle(s, &[i], Ty::Str);
        let Some(i) = self.expr(i)? else {
            return Ok(None);
        };
        Ok(Some(self.temp(ty, Rvalue::HashChunk(s, i))))
    }

    /// `debug(x)`: `[file:line] x = <x's debug form>` on stderr, then `x`.
    /// `eprint(text)` or `eprintln(text)` (`newline`), a string.
    fn stderr_print(&mut self, x: &Expr, newline: bool) -> Value {
        let Some(text) = self.expr(x)? else {
            return Ok(None);
        };
        let text = self.settle(text, &[], Ty::Str);
        let dest = self.local(Ty::Unit, None);
        self.fixed.insert(dest);
        let next = self.block();
        self.terminate(super::Terminator::Call {
            callee: super::Callee::Print {
                newline,
                stderr: true,
            },
            args: vec![text],
            dest,
            next,
            mutable: Vec::new(),
        });
        self.enter(next);
        Ok(Some(Operand::local(dest)))
    }

    fn debug_print(&mut self, call: &Expr, x: &Expr) -> Value {
        let ty = self.checked_ty(x);
        let mut shapes = super::Shapes::default();
        let item = self.debug_item(&ty);
        if item.is_none() {
            self.shape(&ty, x.span, &mut shapes)?;
        }
        let of = self.value_ty(x)?;
        let Some(value) = self.expr(x)? else {
            return Ok(None);
        };
        let value = self.temp(of.clone(), Rvalue::Use(value));
        let form = if let Some(item) = item {
            let Some(form) = self.call_value_item(value.clone(), item)? else {
                return Ok(None);
            };
            form
        } else {
            self.temp(Ty::Str, Rvalue::Debug(value.clone(), of, shapes))
        };
        let (file, line, _) = self.place_of_offset(call.span.start).unwrap_or_default();
        let written = self.source_text(x.span).unwrap_or_default();
        let lead = Operand::Const(Const::Str(format!("[{file}:{line}] {written} = ")));
        let text = self.temp(Ty::Str, Rvalue::Concat(lead, form));
        let print = super::Callee::Print {
            newline: true,
            stderr: true,
        };
        let dest = self.local(Ty::Unit, None);
        self.fixed.insert(dest);
        let next = self.block();
        self.terminate(super::Terminator::Call {
            callee: print,
            args: vec![text],
            dest,
            next,
            mutable: Vec::new(),
        });
        self.enter(next);
        Ok(Some(value))
    }

    /// `$float.name(args)`, one of std's float built-ins, at the call's
    /// float type.
    fn float_builtin(&mut self, call: &Expr, name: &str, args: &[Expr]) -> Value {
        const NAMES: [&str; 13] = [
            "from_f64", "sqrt", "pow", "exp", "ln", "log10", "sin", "cos", "tan", "atan2", "floor",
            "ceil", "round",
        ];
        let Some(name) = NAMES.iter().find(|n| **n == name) else {
            return Err(unsupported("this float built-in", call.span));
        };
        let ty = self.value_ty(call)?;
        let Ty::Float(float) = ty else {
            return Err(unsupported("a float built-in at this type", call.span));
        };
        let Some(ops) = self.operands(args)? else {
            return Ok(None);
        };
        let of = match *name {
            "from_f64" => Ty::Float(super::FloatTy::F64),
            _ => ty.clone(),
        };
        Ok(Some(self.temp(
            ty,
            Rvalue::Number(NumberOp::Float(name, float), of, ops, call.span.start),
        )))
    }

    /// `swap(a, b)`: the two places exchange their values.
    fn swap(&mut self, a: &Expr, b: &Expr) -> Value {
        // A place through a type's `index`: swap a copy, then hand it back.
        if self.write_link(a).is_some() {
            return self.through_index(a, |s, copy| s.swap(copy, b));
        }
        if self.write_link(b).is_some() {
            return self.through_index(b, |s, copy| s.swap(a, copy));
        }
        let Some(first) = self.place_of(a)? else {
            return Ok(None);
        };
        let Some(second) = self.place_of(b)? else {
            return Ok(None);
        };
        let current = self.current.expect("statements go only where control is");
        self.blocks[current.0 as usize]
            .0
            .push(Statement::Swap(first, second));
        Ok(Some(super::lower::unit()))
    }
}

impl Lowerer<'_> {
    /// A `Console`'s reads, and `flush`, which writes nothing more here:
    /// what is printed goes out as it is printed. A line is read by the
    /// real console's own method, which checks it is UTF-8.
    pub(super) fn console_call(&mut self, call: &Expr, key: &str) -> Option<Value> {
        let op = match key {
            "$prelude.Console.read_line" => {
                let ExprKind::Call(callee, _) = &call.kind else {
                    return None;
                };
                let ExprKind::Field(console, _) = &callee.kind else {
                    return None;
                };
                let real = format!(
                    "{}.$Console.read_line@Console",
                    crate::modules::PRELUDE_PATH
                );
                return Some(self.call_instance(call, real, Vec::new(), Some(console), &[]));
            }
            "$prelude.Console.read_bytes" => super::Op::ReadBytes,
            "$prelude.Console.flush" => return Some(Ok(Some(super::lower::unit()))),
            _ => return None,
        };
        Some(
            self.value_ty(call)
                .map(|ty| Some(self.rt(op, Vec::new(), ty, call.span.start))),
        )
    }

    /// The prelude's `read_line()`: the next line's number and bytes.
    fn raw_line(&mut self, call: &Expr) -> Value {
        let ty = self.value_ty(call)?;
        Ok(Some(self.rt(
            super::Op::ReadLine,
            Vec::new(),
            ty,
            call.span.start,
        )))
    }
}
