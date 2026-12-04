//! Exhaustiveness and unreachable arms over nested patterns: the pattern
//! matrix algorithm from Maranget, "Warnings for pattern matching" (2007).
//!
//! A row is one arm's pattern; columns are the values still to match, with
//! their types. Specializing by a constructor keeps the rows that can start
//! with it and opens its payloads as new columns.

use super::patterns::{Ctor, Pat};
use super::{Checker, Type};

/// Stop listing missing cases after this many, so hostile input stays cheap.
const LIMIT: usize = 100;

/// The name of a tuple's hidden constructor.
pub(super) const TUPLE: &str = "()";

type Row = Vec<Pat>;

/// A constructor and its payload types.
type Sig = Vec<(Ctor, Vec<Type>)>;

/// The checker's knowledge of each type's constructors.
pub(super) struct Space<'c> {
    checker: &'c Checker,
}

impl Checker {
    pub(super) fn space(&self) -> Space<'_> {
        Space { checker: self }
    }
}

impl Space<'_> {
    /// Every constructor of `ty`, when there are finitely many.
    fn signature(&self, ty: &Type) -> Option<Sig> {
        if *ty == Type::Bool {
            return Some(vec![
                (Ctor::Bool(true), vec![]),
                (Ctor::Bool(false), vec![]),
            ]);
        }
        if let Some((ctor, fields)) = self.struct_signature(ty) {
            return Some(vec![(ctor, fields)]);
        }
        let variants = self.checker.variants_of(ty)?;
        let numbered = variants.into_iter().enumerate();
        Some(
            numbered
                .map(|(i, (name, p))| (Ctor::Variant(i, name), p))
                .collect(),
        )
    }

    /// Payload types of `ctor` in `ty`; literals have none.
    fn payloads(&self, ty: &Type, ctor: &Ctor) -> Vec<Type> {
        match ctor {
            Ctor::Variant(i, _) => self
                .checker
                .variants_of(ty)
                .and_then(|v| v.into_iter().nth(*i))
                .map(|(_, p)| p)
                .unwrap_or_default(),
            Ctor::Struct(..) => self
                .struct_signature(ty)
                .map(|(_, fields)| fields)
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// A struct's one constructor and its fields' types.
    fn struct_signature(&self, ty: &Type) -> Option<(Ctor, Vec<Type>)> {
        let Type::Struct(key, args) = ty else {
            return None;
        };
        if !self.checker.patterned(key) {
            return None;
        }
        let names: Vec<String> = self.checker.structs[key]
            .fields
            .iter()
            .map(|(f, _)| f.clone())
            .collect();
        let types = names
            .iter()
            .map(|f| self.checker.field_type(key, args, f).unwrap_or(Type::Error))
            .collect();
        Some((super::struct_patterns::struct_ctor(key, names), types))
    }

    /// True if `row` matches a value that no row in `rows` matches.
    pub(super) fn useful(&self, rows: &[Row], row: &[Pat], tys: &[Type]) -> bool {
        let Some((head, rest)) = row.split_first() else {
            return rows.is_empty();
        };
        let (ty, rest_tys) = tys.split_first().expect("a type per column");
        match head {
            // Split into pieces each earlier range holds whole or not at all.
            Pat::Ctor(Ctor::Range(lo, hi), _) => pieces(rows, *lo, *hi)
                .into_iter()
                .any(|piece| self.useful(&specialize(rows, &piece, 0), rest, rest_tys)),
            Pat::Ctor(c, args) => {
                let sub = self.payloads(ty, c);
                let q = [args.as_slice(), rest].concat();
                self.useful(
                    &specialize(rows, c, sub.len()),
                    &q,
                    &[&sub, rest_tys].concat(),
                )
            }
            Pat::Wild => match self.signature(ty) {
                // Every constructor appears: `_` is useful if it is useful under one of them.
                Some(sig) if sig.iter().all(|(c, _)| heads(rows).contains(c)) => {
                    sig.iter().any(|(c, sub)| {
                        let q = [vec![Pat::Wild; sub.len()].as_slice(), rest].concat();
                        self.useful(
                            &specialize(rows, c, sub.len()),
                            &q,
                            &[sub, rest_tys].concat(),
                        )
                    })
                }
                _ => self.useful(&default(rows), rest, rest_tys),
            },
        }
    }

    /// Value vectors that no row matches, written with `_` wherever any value
    /// does; at most `LIMIT` of them.
    pub(super) fn missing(&self, rows: &[Row], tys: &[Type]) -> Vec<Row> {
        let Some((ty, rest_tys)) = tys.split_first() else {
            return if rows.is_empty() {
                vec![vec![]]
            } else {
                Vec::new()
            };
        };
        let mut out = Vec::new();
        let Some(sig) = self.signature(ty) else {
            // Integers and strings: no literal list is ever complete.
            for w in self.missing(&default(rows), rest_tys) {
                out.push([vec![Pat::Wild], w].concat());
            }
            return out;
        };
        let used = heads(rows);
        let mut unused_rest: Option<Vec<Row>> = None;
        for (c, sub) in sig {
            let found = if used.contains(&c) {
                // Look inside: some payload combination may be missing.
                let inner = self.missing(
                    &specialize(rows, &c, sub.len()),
                    &[sub.as_slice(), rest_tys].concat(),
                );
                inner
                    .into_iter()
                    .map(|w| {
                        let (args, rest) = w.split_at(sub.len());
                        [vec![Pat::Ctor(c.clone(), args.to_vec())], rest.to_vec()].concat()
                    })
                    .collect()
            } else {
                // No arm starts with `c`: only `_` rows can match it.
                let rest =
                    unused_rest.get_or_insert_with(|| self.missing(&default(rows), rest_tys));
                let head = Pat::Ctor(c.clone(), vec![Pat::Wild; sub.len()]);
                rest.iter()
                    .map(|w| [vec![head.clone()], w.clone()].concat())
                    .collect::<Vec<_>>()
            };
            for w in found {
                if out.len() >= LIMIT {
                    return out;
                }
                out.push(w);
            }
        }
        out
    }
}

/// The constructors heading the rows' first column.
fn heads(rows: &[Row]) -> Vec<Ctor> {
    rows.iter()
        .filter_map(|row| match row.first() {
            Some(Pat::Ctor(c, _)) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

/// The rows that can start with `ctor`, with its payloads opened as columns.
fn specialize(rows: &[Row], ctor: &Ctor, arity: usize) -> Vec<Row> {
    rows.iter()
        .filter_map(|row| {
            let (head, rest) = row.split_first()?;
            let opened = match head {
                Pat::Ctor(c, args) if covers(c, ctor) => args.clone(),
                Pat::Ctor(..) => return None,
                Pat::Wild => vec![Pat::Wild; arity],
            };
            Some([opened.as_slice(), rest].concat())
        })
        .collect()
}

/// True if a row headed by `c` matches every value `ctor` stands for: the
/// same constructor, or a range holding the other.
fn covers(c: &Ctor, ctor: &Ctor) -> bool {
    match (c, ctor) {
        (Ctor::Range(a, b), Ctor::Range(x, y)) => a <= x && y <= b,
        _ => c == ctor,
    }
}

/// `lo..=hi` cut wherever a range heading `rows` starts or ends inside it,
/// so each piece lies wholly inside or outside every one of them.
fn pieces(rows: &[Row], lo: i128, hi: i128) -> Vec<Ctor> {
    let mut cuts = vec![lo, hi + 1];
    for row in rows {
        if let Some(Pat::Ctor(Ctor::Range(a, b), _)) = row.first() {
            cuts.extend([*a, *b + 1].into_iter().filter(|&p| lo < p && p <= hi));
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|w| Ctor::Range(w[0], w[1] - 1))
        .collect()
}

/// The rows starting with `_`, without that column.
fn default(rows: &[Row]) -> Vec<Row> {
    rows.iter()
        .filter(|row| row.first() == Some(&Pat::Wild))
        .map(|row| row[1..].to_vec())
        .collect()
}

/// A pattern in source syntax. At the top level a variant whose payloads are
/// all `_` prints as its name alone (`.Rect`).
pub(super) fn show(pat: &Pat, top: bool) -> String {
    match pat {
        Pat::Wild => "_".into(),
        // A tuple's constructor is hidden: its elements, in parentheses.
        Pat::Ctor(Ctor::Variant(_, name), args) if name == TUPLE => {
            let args: Vec<String> = args.iter().map(|a| show(a, false)).collect();
            format!("({})", args.join(", "))
        }
        Pat::Ctor(Ctor::Variant(_, name), args)
            if args.is_empty() || (top && args.iter().all(|a| *a == Pat::Wild)) =>
        {
            format!(".{name}")
        }
        Pat::Ctor(Ctor::Variant(_, name), args) => {
            let args: Vec<String> = args.iter().map(|a| show(a, false)).collect();
            format!(".{name}({})", args.join(", "))
        }
        Pat::Ctor(Ctor::Bool(b), _) => b.to_string(),
        Pat::Ctor(Ctor::Range(lo, hi), _) if lo == hi => lo.to_string(),
        Pat::Ctor(Ctor::Range(lo, hi), _) => format!("{lo}..={hi}"),
        Pat::Ctor(Ctor::Const(key), _) => format!("== {}", key.rsplit('.').next().unwrap_or(key)),
        Pat::Ctor(Ctor::Str(text), _) => format!("{text:?}"),
        Pat::Ctor(Ctor::Type(ty), _) => format!("_: {ty}"),
        // Any value of the struct: `_`, as before structs had patterns.
        Pat::Ctor(Ctor::Struct(..), args) if args.iter().all(|a| *a == Pat::Wild) => "_".into(),
        Pat::Ctor(Ctor::Struct(name, fields), args) => {
            let written: Vec<String> = fields
                .iter()
                .zip(args)
                .filter(|(_, a)| **a != Pat::Wild)
                .map(|(f, a)| format!("{f}: {}", show(a, false)))
                .collect();
            let rest = if written.len() < fields.len() {
                ", .."
            } else {
                ""
            };
            format!("{name} {{ {}{rest} }}", written.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::check::test_util::{diagnostics, errors, ok, warnings};

    const SHAPE: &str = "enum Shape { Circle(f64), Rect(f64, f64), Empty }\nenum B { P(bool, bool) }\nenum Many { A, B, C, D, E }\n";

    fn main(body: &str) -> String {
        format!(
            "{SHAPE}fun main() {{ let s: Option<Shape> = None; let b = B.P(true, false); let m = Many.A; {body} }}"
        )
    }

    #[test]
    fn complete_nested_matches_pass() {
        ok(&main(
            "let a = match s { .Some(.Circle(_)) => 1, .Some(.Rect(_, _)) => 2, .Some(.Empty) => 3, .None => 4 };",
        ));
        ok(&main(
            "let a = match b { .P(true, _) => 1, .P(false, _) => 2 };",
        ));
    }

    #[test]
    fn missing_cases_are_listed_as_patterns() {
        let d = diagnostics(&main(
            "let a = match s { .Some(.Circle(_)) => 1, .Some(.Empty) => 3 };",
        ));
        assert_eq!(
            (d[0].code, d[0].message.as_str()),
            (
                "E0417",
                "non-exhaustive match: `.None`, `.Some(.Rect(_, _))` not covered"
            )
        );
        let d = diagnostics(&main("let a = match m { .A => 1 };"));
        assert_eq!(
            d[0].message,
            "non-exhaustive match: `.B`, `.C`, `.D` and 1 more not covered"
        );
        // A guarded arm never counts.
        assert_eq!(
            errors(&main(
                "let a = match b { .P(true, _) => 1, .P(false, x) if x => 2 };"
            )),
            [("E0417", "match b")]
        );
        // Literals inside variants never complete a match without a catch-all.
        assert_eq!(
            errors(&main(
                "let a = match s { .Some(.Circle(_)) => 1, .None => 2, .Some(.Rect(_, _)) => 3, .Some(.Empty) => 4 }; let p = Some(1); let q = match p { .Some(1) => 1, .None => 0 };"
            )),
            [("E0417", "match p")]
        );
    }

    #[test]
    fn a_tuples_missing_case_prints_as_a_tuple() {
        let message = |body: &str| diagnostics(&main(body))[0].message.clone();
        assert_eq!(
            message("let t = (true, 1); let a = match t { (true, _) => 1 };"),
            "non-exhaustive match: `(false, _)` not covered"
        );
        assert_eq!(
            message(
                "let o = Some((true, false)); let a = match o { .Some((true, _)) => 1, .None => 2 };"
            ),
            "non-exhaustive match: `.Some((false, true))`, `.Some((false, false))` not covered"
        );
    }

    #[test]
    fn unreachable_arms_include_combined_coverage() {
        assert_eq!(
            warnings(&main(
                "let a = match s { .Some(_) => 1, .None => 2, .Some(.Empty) => 3 };"
            )),
            [("W0102", ".Some(.Empty)")]
        );
        assert_eq!(
            warnings(&main(
                "let a = match b { .P(true, _) => 1, .P(_, true) => 2, .P(false, false) => 3, .P(_, _) => 4 };"
            )),
            [("W0102", ".P(_, _)")]
        );
        // After a guarded arm, the same pattern is still reachable.
        ok(&main(
            "let a = match b { .P(x, _) if x => 1, .P(_, _) => 2 };",
        ));
    }
}
