//! The built-in methods: `push`, `pop` and `clear` on arrays, `slice` on
//! strings, the wrapping and counting methods on integers, and the methods
//! of boxes, tasks, channels and actors.

use super::channels::{TRY_RECV, TRY_SEND};
use super::methods::Method;
use super::{End, Type};
use crate::span::Span;

/// `push`, `pop` and `clear` on an array, with a
/// `mut self` receiver; `slice(from, to)` on a string, with `self`. An
/// array's built-ins follow the `mut self` place rules, but read the array
/// before changing it, so E0508 doesn't apply to their arguments.
pub(super) fn builtin(receiver: &Type, name: &str) -> Option<Method> {
    let (params, ret, mutable) = match (receiver, name) {
        (Type::Array(element), "push") => (vec![(**element).clone()], Type::Unit, true),
        (Type::Array(element), "pop") => (Vec::new(), Type::Option(element.clone()), true),
        (Type::Array(_), "clear") => (Vec::new(), Type::Unit, true),
        (Type::String, "slice") => (vec![Type::I64, Type::I64], Type::String, false),
        // A view's parts and copies; only a `MutView` writes.
        (Type::View(..), "slice") => (vec![Type::I64, Type::I64], receiver.clone(), false),
        // A C integer element is copied as Lugha's `i64` or `u64`.
        (Type::View(_, element), "to_array") => {
            let seen = super::c_ints::seen(element);
            (Vec::new(), Type::Array(Box::new(seen)), false)
        }
        (Type::View(true, element), "copy_from") => {
            let seen = super::c_ints::seen(element);
            (vec![Type::Array(Box::new(seen))], Type::Unit, false)
        }
        // How completion shows `p.view(n, f)`; calls are typed by
        // `cptr_view`, which reads `T` and `R` from `f`.
        (Type::Handle(k), "view") if k == "CPtr" => {
            let (t, r) = (Type::Param("T".into()), Type::Param("R".into()));
            let view = Type::View(false, Box::new(t));
            (
                vec![Type::U64, Type::Fun(vec![view], Box::new(r.clone()))],
                r,
                false,
            )
        }
        // A box's whole API besides `Ref.new`; plain `self`, since they
        // change the box, not the handle.
        (Type::Ref(inner), "get") => (Vec::new(), (**inner).clone(), false),
        (Type::Ref(inner), "set") => (vec![(**inner).clone()], Type::Unit, false),
        (Type::Ref(inner), "update") => {
            let f = Type::Fun(vec![(**inner).clone()], inner.clone());
            (vec![f], Type::Unit, false)
        }
        (Type::Ref(_), "is") => (vec![receiver.clone()], Type::Bool, false),
        // A weak reference's whole API besides `Weak.new`: the box, if it
        // is still there.
        (Type::Weak(inner), "get") => (
            Vec::new(),
            Type::Option(Box::new(Type::Ref(inner.clone()))),
            false,
        ),
        // A task's result, and each end of a channel's API besides
        // `Chan<T>.new(n)`; plain `self`, as for boxes.
        (Type::Task(inner), "join") => (Vec::new(), super::scopes::joined(inner), false),
        (Type::Task(_), "cancel" | "name") => (vec![Type::String], Type::Unit, false),
        (Type::Chan(End::Send, inner), "send") => (vec![(**inner).clone()], Type::Unit, false),
        (Type::Chan(End::Send | End::Ring, inner), "try_send") => {
            let tried = Type::Enum(TRY_SEND.to_string(), vec![(**inner).clone()]);
            (vec![(**inner).clone()], tried, false)
        }
        (Type::Chan(End::Send | End::Ring, _), "close") => (Vec::new(), Type::Unit, false),
        (Type::Chan(End::Recv, inner), "recv") => (Vec::new(), Type::Option(inner.clone()), false),
        // An iterator: `for x of rx` runs until the channel is closed and empty.
        (Type::Chan(End::Recv, inner), "next") => (Vec::new(), Type::Option(inner.clone()), true),
        (Type::Chan(End::Recv, inner), "try_recv") => {
            let tried = Type::Enum(TRY_RECV.to_string(), vec![(**inner).clone()]);
            (Vec::new(), tried, false)
        }
        (Type::Chan(_, _), "is") => (vec![receiver.clone()], Type::Bool, false),
        // Every actor handle's own messages.
        (Type::Actor(..), "stop") => (Vec::new(), Type::Unit, false),
        (Type::Actor(..), "is") => (vec![receiver.clone()], Type::Bool, false),
        (Type::String, "to_bytes") => (Vec::new(), Type::Array(Box::new(Type::U8)), false),
        (int, "wrapping_add" | "wrapping_sub" | "wrapping_mul") if int.is_integer() => {
            (vec![int.clone()], int.clone(), false)
        }
        // `None` instead of a panic, clamped, or rotated.
        (int, "checked_add" | "checked_sub" | "checked_mul" | "checked_div")
            if int.is_integer() =>
        {
            (
                vec![int.clone()],
                Type::Option(Box::new(int.clone())),
                false,
            )
        }
        (int, "saturating_add" | "saturating_sub" | "saturating_mul") if int.is_integer() => {
            (vec![int.clone()], int.clone(), false)
        }
        (int, "rotate_left" | "rotate_right") if int.is_integer() => {
            (vec![Type::I64], int.clone(), false)
        }
        (int, "count_ones" | "leading_zeros" | "trailing_zeros") if int.is_integer() => {
            (Vec::new(), Type::I64, false)
        }
        // A float's IEEE 754 bits.
        (float, "to_bits") if float.is_float() => (Vec::new(), super::bits_of(float), false),
        _ => return None,
    };
    Some(Method {
        receiver: Some(mutable),
        params,
        muts: Vec::new(),
        ret,
        span: Span::new(0, 0),
        generics: Vec::new(),
        outer: 0,
        key: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use crate::check::test_util::{errors, ok};

    #[test]
    fn arrays_grow_through_push_pop_and_clear() {
        use crate::check::Type;
        use crate::check::test_util::let_type;
        let src = "fun main() { let mut xs = [1]; xs.push(2); let p = xs.pop(); xs.clear(); }";
        assert_eq!(let_type(src, "p"), Type::Option(Box::new(Type::I64)));
        ok("fun main() { let mut xs = [1]; xs.push(xs[0]); let mut g = [[1]]; g.push(g[0]); }");
        assert_eq!(
            errors("fun main() { let mut xs = [1]; xs.push(2.5); }"),
            [("E0401", "2.5")]
        );
        assert_eq!(
            errors("fun main() { let mut xs = [1]; xs.push(); }"),
            [("E0405", "xs.push()")]
        );
        assert_eq!(
            errors("fun main() { let mut xs = [1]; xs.insert(0); }"),
            [("E0415", "insert")]
        );
        assert_eq!(
            errors("fun main() { let mut s = \"a\"; s.push(1); }"),
            [("E0415", "push")]
        );
        let d = crate::check::test_util::diagnostics("fun main() { let xs = [1]; xs.push(2); }");
        assert_eq!(
            (d[0].code, d[0].message.as_str()),
            (
                "E0501",
                "cannot call `mut self` method `push` on `xs`: it is not mutable"
            )
        );
        assert_eq!(
            errors("fun main() { let mut xs = [1]; for x of mut xs { xs.push(x); } }"),
            [("E0507", "xs")]
        );
        // A plain loop holds the array it started with: the body may grow it.
        ok("fun main() { let mut xs = [1]; for x of xs { xs.push(x); } }");
    }

    #[test]
    fn integers_have_wrapping_and_counting_methods() {
        use crate::check::Type;
        use crate::check::test_util::let_type;
        let at = |body: &str| let_type(&format!("fun main() {{ {body} }}"), "r");
        for (ty, expected) in [("u8", Type::U8), ("i32", Type::I32), ("u64", Type::U64)] {
            assert_eq!(
                at(&format!("let a: {ty} = 1; let r = a.wrapping_add(1);")),
                expected
            );
        }
        assert_eq!(at("let a: u32 = 1; let r = a.count_ones();"), Type::I64);
        assert_eq!(at("let a: i64 = 1; let r = a.leading_zeros();"), Type::I64);
        assert_eq!(at("let r = (5).trailing_zeros();"), Type::I64);
        let codes = |body: &str| {
            let src = format!("fun main() {{ {body} }}");
            errors(&src).into_iter().map(|(c, _)| c).collect::<Vec<_>>()
        };
        assert_eq!(codes("let x: u32 = 1; let r = x.swap_bytes();"), ["E0415"]);
        assert_eq!(
            codes("let f: f64 = 1.0; let r = f.count_ones();"),
            ["E0415"]
        );
        assert_eq!(
            codes("let b = true; let r = b.wrapping_add(true);"),
            ["E0415"]
        );
        assert_eq!(
            codes("let a: i64 = 1; let r = a.wrapping_add();"),
            ["E0405"]
        );
        assert_eq!(
            codes("let a: u32 = 1; let b: u64 = 2; let r = a.wrapping_add(b);"),
            ["E0403"]
        );
    }

    #[test]
    fn option_and_result_unwrap_and_expect() {
        use crate::check::Type;
        use crate::check::test_util::let_type;
        let at = |body: &str| let_type(&format!("fun main() {{ {body} }}"), "r");
        assert_eq!(at("let o = Some(1); let r = o.unwrap();"), Type::I64);
        assert_eq!(at("let o = Some(1.5); let r = o.expect(\"x\");"), Type::F64);
        let res = "let x: Result<string, i64> = Ok(\"a\");";
        assert_eq!(at(&format!("{res} let r = x.unwrap();")), Type::String);
        assert_eq!(
            at(&format!("{res} let r = x.expect(\"no\");")),
            Type::String
        );
        let codes = |body: &str| {
            let src = format!("fun main() {{ {body} }}");
            errors(&src).into_iter().map(|(c, _)| c).collect::<Vec<_>>()
        };
        assert_eq!(codes("let n = 1; let r = n.unwrap();"), ["E0415"]);
        assert_eq!(codes("let s = \"a\"; let r = s.expect(\"x\");"), ["E0415"]);
        assert_eq!(codes("let o = Some(1); let r = o.expect(1);"), ["E0401"]);
        assert_eq!(codes("let o = Some(1); let r = o.unwrap(1);"), ["E0405"]);
        ok("fun main() { let mut a = 7; a %= 2; let mut f = 7.5; f %= 2.0; }");
        assert_eq!(codes("let mut s = \"a\"; s %= 2;"), ["E0404"]);
    }

    #[test]
    fn checked_saturating_and_rotating_methods() {
        use crate::check::Type;
        use crate::check::test_util::let_type;
        let at = |body: &str| let_type(&format!("fun main() {{ {body} }}"), "r");
        assert_eq!(
            at("let a: i16 = 1; let r = a.checked_add(2);"),
            Type::Option(Box::new(Type::I16))
        );
        assert_eq!(
            at("let a: u32 = 1; let r = a.checked_div(0);"),
            Type::Option(Box::new(Type::U32))
        );
        assert_eq!(at("let a: u8 = 1; let r = a.saturating_mul(3);"), Type::U8);
        assert_eq!(at("let a: u16 = 1; let r = a.rotate_left(-3);"), Type::U16);
        assert_eq!(
            errors("fun main() { let a: i16 = 1; let b: u8 = 2; let r = a.checked_sub(b); }"),
            [("E0403", "b")]
        );
        assert_eq!(
            errors("fun main() { let a: u16 = 1; let n: i32 = 2; let r = a.rotate_right(n); }"),
            [("E0403", "n")]
        );
        assert_eq!(
            errors("fun main() { let f = 1.5; let r = f.saturating_add(1.0); }"),
            [("E0415", "saturating_add")]
        );
        assert_eq!(
            errors("fun main() { let a = 1; let r = a.checked_mul(); }"),
            [("E0405", "a.checked_mul()")]
        );
    }
}
