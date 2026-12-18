//! `x.debug()` in the interpreter: a value's debug form, as the prelude's
//! `Debug` blocks build it in compiled code. Strings are quoted with their
//! escapes, structs show their bare names and fields, variants their names
//! and payloads; a part is always in its own debug form.

use super::interp::{Stop, Value};
use super::interp_heap::{Contents, Heap};
use super::interp_text::float_text;
use super::{Shape, Shapes, Ty};

/// Appends the debug form of `value`, of type `ty`, to `out`.
pub(super) fn debug(
    value: &Value,
    ty: &Ty,
    shapes: &Shapes,
    heap: &Heap,
    out: &mut String,
) -> Result<(), Stop> {
    // A slot kept in a box shows what the box holds.
    if let Value::Obj(r) = value
        && let Contents::Boxed(inner) = heap.get(*r)?
    {
        return debug(inner, ty, shapes, heap, out);
    }
    match (ty, value) {
        (Ty::Int(_), Value::Int(n)) => out.push_str(&n.to_string()),
        (Ty::Bool, Value::Bool(b)) => out.push_str(&b.to_string()),
        (Ty::Char, Value::Int(n)) => out.push_str(&quote_char(super::interp_eval::char_of(*n)?)),
        (Ty::Float(_), Value::Float(x, float)) => out.push_str(&float_text(*x, *float)),
        (Ty::Unit, _) => out.push_str("()"),
        // Which function it is stays hidden, as compiled code hides it.
        (Ty::Fun(..), _) => out.push_str("<fun>"),
        // Tasks and channels' ends print as compiled code prints them.
        (Ty::Task(_), _) => out.push_str("<task>"),
        (Ty::Actor(name), _) => {
            let name = super::ty::actor_shown(name);
            out.push_str(&format!("<actor {name}>"))
        }
        (Ty::Sender(_) | Ty::Receiver(_), _) => out.push_str("<chan>"),
        // Never the box's contents, so a back-link doesn't print its parent.
        (Ty::Weak(_), _) => out.push_str("Weak(…)"),
        (Ty::Ref(inner), Value::Obj(r)) => {
            let Contents::Cell(held) = heap.get(*r)? else {
                return Err(Stop::Bug("a box that isn't one".into()));
            };
            // A box already being printed further out: a cycle.
            if heap.printing.borrow().contains(r) {
                out.push_str("Ref(…)");
                return Ok(());
            }
            heap.printing.borrow_mut().push(*r);
            out.push_str("Ref(");
            let shown = debug(held, inner, shapes, heap, out);
            heap.printing.borrow_mut().pop();
            shown?;
            out.push(')');
        }
        // The value inside, by the type its table names.
        (Ty::Interface(_), _) => {
            let (table, inner) = super::interp_interfaces::inside(heap, value)?;
            let shapes = (table.shapes.as_ref())
                .ok_or_else(|| Stop::Bug(format!("no debug form for `{}`", table.name)))?;
            return debug(&inner, &table.concrete, shapes, heap, out);
        }
        (Ty::Str, _) => quote(heap.text(value)?, out),
        (Ty::Array(element), Value::Obj(r)) => {
            let Contents::Items(items) = heap.get(*r)? else {
                return Err(Stop::Bug("an array that isn't one".into()));
            };
            out.push('[');
            parts(
                items,
                &vec![(**element).clone(); items.len()],
                shapes,
                heap,
                out,
            )?;
            out.push(']');
        }
        (Ty::Option(_), Value::Variant(0, _)) => out.push_str("None"),
        (Ty::Option(inner), Value::Variant(_, payload)) => {
            out.push_str("Some(");
            parts(payload, std::slice::from_ref(&**inner), shapes, heap, out)?;
            out.push(')');
        }
        (Ty::Struct(name), Value::Parts(fields)) => match shapes.0.get(name) {
            Some(Shape::Struct {
                tuple: true,
                fields: types,
                ..
            }) => {
                let types: Vec<Ty> = types.iter().map(|(_, t)| t.clone()).collect();
                out.push('(');
                parts(fields, &types, shapes, heap, out)?;
                out.push(')');
            }
            Some(Shape::Struct {
                bare,
                fields: types,
                ..
            }) if types.is_empty() => {
                out.push_str(bare);
                out.push_str(" {}");
            }
            Some(Shape::Struct {
                bare,
                fields: types,
                ..
            }) => {
                out.push_str(bare);
                out.push_str(" { ");
                for (i, (value, (name, ty))) in fields.iter().zip(types).enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(name);
                    out.push_str(": ");
                    debug(value, ty, shapes, heap, out)?;
                }
                out.push_str(" }");
            }
            _ => return Err(Stop::Bug(format!("no shape for `{name}`"))),
        },
        (Ty::Enum(name), Value::Variant(index, payload)) => {
            let Some(Shape::Enum(variants)) = shapes.0.get(name) else {
                return Err(Stop::Bug(format!("no shape for `{name}`")));
            };
            let (variant, types) = &variants[*index as usize];
            out.push_str(variant);
            if !types.is_empty() {
                out.push('(');
                parts(payload, types, shapes, heap, out)?;
                out.push(')');
            }
        }
        (ty, value) => return Err(Stop::Bug(format!("`debug` of {value:?} as {ty:?}"))),
    }
    Ok(())
}

/// `values`, each of its type in `types`, joined by `, `.
fn parts(
    values: &[Value],
    types: &[Ty],
    shapes: &Shapes,
    heap: &Heap,
    out: &mut String,
) -> Result<(), Stop> {
    for (i, (value, ty)) in values.iter().zip(types).enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        debug(value, ty, shapes, heap, out)?;
    }
    Ok(())
}

/// `text` between double quotes, with `"`, `\` and control bytes escaped
/// as the runtime escapes them.
/// `c` quoted as the runtime quotes a `char`: `'a'`, `'\''`, `'\u{01}'`.
pub(super) fn quote_char(c: char) -> String {
    match c {
        '\'' => "'\\''".into(),
        '\\' => "'\\\\'".into(),
        '\n' => "'\\n'".into(),
        '\t' => "'\\t'".into(),
        '\r' => "'\\r'".into(),
        '\0' => "'\\0'".into(),
        c if (c as u32) < 0x20 => format!("'\\u{{{:02x}}}'", c as u32),
        c => format!("'{c}'"),
    }
}

fn quote(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{{{:02x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn strings_quote_as_the_runtime_quotes_them() {
        let mut out = String::new();
        quote("a\"b\\c\nd\te\rf\u{1}g é", &mut out);
        assert_eq!(out, "\"a\\\"b\\\\c\\nd\\te\\rf\\u{01}g é\"");
    }
}
