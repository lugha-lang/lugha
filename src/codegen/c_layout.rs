//! An extern struct's or union's layout as C sees it on one target: its
//! size, alignment and each field's offset, from the same rules codegen
//! lays it out with, for tools that compare layouts across targets
//! without building for each.

use super::c_ints::settled_structs;
use super::structs::layout;
use super::targets::Target;
use crate::check::{Enums, Structs, Type, UNION_MARK};

/// Where C finds a struct's or union's bytes on one target.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CLayout {
    pub size: u64,
    pub align: u64,
    /// Each field, in declaration order, with its offset in bytes (0 for
    /// every field of a union).
    pub fields: Vec<(String, u64)>,
}

/// The layout of struct or union `key` of `structs` (the checker's tables,
/// C integers not yet settled) on `target`; `None` if it isn't there.
pub fn c_layout(key: &str, structs: &Structs, enums: &Enums, target: Target) -> Option<CLayout> {
    let settled = settled_structs(structs, target);
    let fields = settled.get(key)?;
    let ptr = target.pointer_bytes();
    let ty = Type::Struct(key.to_string(), Vec::new());
    let (size, align) = layout(&ty, &settled, enums, ptr);
    let union = fields.first().is_some_and(|(name, _)| name == UNION_MARK);
    let mut offsets = Vec::new();
    let mut at = 0u64;
    for (name, field) in fields.iter().skip(usize::from(union)) {
        if union {
            offsets.push((name.clone(), 0));
            continue;
        }
        let (field_size, field_align) = layout(field, &settled, enums, ptr);
        at = at.next_multiple_of(field_align);
        offsets.push((name.clone(), at));
        at += field_size;
    }
    Some(CLayout {
        size,
        align,
        fields: offsets,
    })
}

#[cfg(test)]
mod tests {
    use super::{CLayout, c_layout};
    use crate::check::{CInt, CIntKind, Enums, Structs, Type, UNION_MARK};
    use crate::codegen::Target;

    fn c(kind: CIntKind) -> Type {
        Type::CInt(CInt { kind, bytes: 0 })
    }

    fn fields(list: &[(&str, u64)]) -> Vec<(String, u64)> {
        list.iter().map(|(n, o)| (n.to_string(), *o)).collect()
    }

    #[test]
    fn c_integers_take_each_targets_width() {
        let structs: Structs = [(
            "Span".to_string(),
            vec![
                ("start".into(), c(CIntKind::Size)),
                ("end".into(), c(CIntKind::Size)),
            ],
        )]
        .into();
        let enums = Enums::new();
        let at = |t| c_layout("Span", &structs, &enums, t).expect("a struct");
        assert_eq!(
            at(Target::X86_64Linux),
            CLayout {
                size: 16,
                align: 8,
                fields: fields(&[("start", 0), ("end", 8)])
            }
        );
        assert_eq!(
            at(Target::Armv7Linux),
            CLayout {
                size: 8,
                align: 4,
                fields: fields(&[("start", 0), ("end", 4)])
            }
        );
        let long: Structs = [("L".to_string(), vec![("n".into(), c(CIntKind::Long))])].into();
        let size = |t| c_layout("L", &long, &enums, t).expect("a struct").size;
        assert_eq!(
            (size(Target::X86_64Linux), size(Target::X86_64Windows)),
            (8, 4)
        );
    }

    #[test]
    fn fields_are_padded_to_their_alignment() {
        let structs: Structs = [(
            "P".to_string(),
            vec![("flag".into(), Type::Bool), ("x".into(), Type::F64)],
        )]
        .into();
        let found = c_layout("P", &structs, &Enums::new(), Target::X86_64Linux);
        assert_eq!(
            found.expect("a struct"),
            CLayout {
                size: 16,
                align: 8,
                fields: fields(&[("flag", 0), ("x", 8)])
            }
        );
    }

    #[test]
    fn a_unions_fields_all_start_at_zero() {
        let structs: Structs = [(
            "U".to_string(),
            vec![
                (UNION_MARK.into(), Type::Unit),
                ("i".into(), Type::I32),
                ("d".into(), Type::F64),
            ],
        )]
        .into();
        let found = c_layout("U", &structs, &Enums::new(), Target::Wasm32);
        assert_eq!(
            found.expect("a union"),
            CLayout {
                size: 8,
                align: 8,
                fields: fields(&[("i", 0), ("d", 0)])
            }
        );
        assert!(c_layout("Missing", &structs, &Enums::new(), Target::Wasm32).is_none());
    }

    #[test]
    fn every_target_is_listed_once() {
        let mut triples: Vec<&str> = Target::ALL.iter().map(|t| t.triple()).collect();
        triples.sort_unstable();
        triples.dedup();
        assert_eq!(triples.len(), Target::ALL.len());
    }
}
