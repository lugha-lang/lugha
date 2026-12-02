//! Values C holds between calls in the checker: the prelude's `Held<T>`, a
//! handle the runtime's table keeps, may cross an exported function's
//! boundary (as itself or in an `Option`), and its two built-ins are
//! generic in what they keep.

use super::{Checker, Type};
use crate::ast::Expr;

/// The prelude's `Held`, a handle to a value C holds.
pub const HELD: &str = "$prelude.Held";

/// True for `Held<T>`.
pub fn is_held(ty: &Type) -> bool {
    matches!(ty, Type::Struct(key, _) if key == HELD)
}

/// True for `Held<T>` or `Option<Held<T>>`: what crosses to C as a
/// `LughaHeld`, the handle's 64-bit word (0 for `None`).
pub fn crosses_as_held(ty: &Type) -> bool {
    is_held(ty) || matches!(ty, Type::Option(inner) if is_held(inner))
}

impl Checker {
    /// `$os.held_put(value)`, a `u64`, and `$os.held_get(held)`, the type
    /// `held` keeps; `None` for any other `$os` built-in.
    pub(super) fn held_call(&mut self, op: &str, args: &[Expr]) -> Option<Type> {
        let ("held_put" | "held_get", [arg]) = (op, args) else {
            return None;
        };
        let ty = self.expr(arg, None);
        Some(match (op, ty) {
            ("held_put", _) => Type::U64,
            (_, Type::Struct(key, kept)) if key == HELD => {
                kept.into_iter().next().unwrap_or(Type::Error)
            }
            _ => Type::Error,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::check::test_util::{errors, ok};

    const TALLY: &str = "struct Tally { name: string, start: i64 }\n";

    #[test]
    fn a_held_value_crosses_an_export_and_reads_back() {
        ok(&format!(
            "{TALLY}extern fun open(n: string): Held<Tally> = Held.new(Tally {{ name: n, start: 0 }});\n\
             extern fun name(t: Held<Tally>): string = t.value().name;\n\
             extern fun maybe(t: Option<Held<Tally>>): Option<Held<Tally>> = t;\n\
             fun main() {{}}"
        ));
    }

    #[test]
    fn a_held_value_is_an_ordinary_value_in_lugha() {
        ok(&format!(
            "{TALLY}struct Keep {{ t: Held<Tally> }}\n\
             fun main() {{ let k = Keep {{ t: Held.new(Tally {{ name: \"a\", start: 1 }}) }}; let n: i64 = k.t.value().start; debug(n); }}"
        ));
    }

    #[test]
    fn what_isnt_sendable_cant_be_held() {
        let found = errors("fun main() { let r = Ref.new(1); let h = Held.new(r); }");
        assert!(!found.is_empty(), "a Ref can't be held");
        let found = errors("extern fun f(h: Held<Ref<i64>>) {}\nfun main() {}");
        assert!(!found.is_empty(), "a Ref can't be held");
    }
}
