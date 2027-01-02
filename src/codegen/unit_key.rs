//! A unit's key, worked out from the MIR before the unit is lowered: if a
//! kept object was made under the same key, the unit isn't lowered at all.
//!
//! What a unit's code depends on is recorded when it is made: each body
//! its module defines or declares ([`deps_of`]). Its key is then taken
//! over those bodies as they are now, with the settings and what the whole
//! program shares ([`ProgramPart`]). A unit can only come to need another
//! body through a change to one of its own or to the shared part, both in
//! the key, so the recorded list stays whole. `LUGHA_UNITS_CHECK=1` checks
//! this against the unit's IR (`codegen::emit_units`).
//!
//! A body's source offsets are in its key: they become the places a
//! panic reports. Each file's offsets start at a whole MiB
//! (`modules::next_base`), so an edit moves only the edited file's; and a
//! body's key holds its file's line breaks too, since an edit that keeps a
//! file's length can still move its lines.

use std::collections::HashMap;
use std::sync::OnceLock;

use inkwell::module::Module;

use super::program::Shared;
use super::units::{UnitPlan, module_of};
use super::{Cpu, Instruments, ModuleSource, Target};
use crate::check::Checked;
use crate::mir::{Body, Program};

/// A body a unit's code names: defined in it (its own, or a copy), or
/// declared and defined in another unit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dep {
    pub name: String,
    pub defined: bool,
}

/// What every unit's key holds alike: the settings, the layouts, tables
/// and declarations codegen reads outside any one body, and the source
/// files' names.
pub(super) struct ProgramPart(u128);

impl ProgramPart {
    /// The shared part for `program` built with `settings`; `declarations`
    /// as `program::declarations_digest` gives them.
    pub(super) fn new(
        (checked, program, shared): (&Checked, &Program, &Shared),
        (sources, declarations): (&[ModuleSource], &(Vec<u8>, String)),
        (cpu, target, costs, comdats): (Cpu, Target, Instruments, bool),
    ) -> ProgramPart {
        let mut text = format!("{cpu:?} {} {costs:?} {comdats} O0\n", target.triple());
        let names: Vec<&str> = sources.iter().map(|s| s.name).collect();
        text.push_str(&format!("{names:?}\n{}\n", declarations.1));
        text.push_str(&format!(
            "{:?}\n{}\n",
            program.tables,
            shared.types.digest()
        ));
        text.push_str(&sorted(&checked.structs));
        text.push_str(&sorted(&checked.enums));
        text.push_str(&sorted(&checked.interfaces));
        text.push_str(&sorted(&checked.impls));
        text.push_str(&sorted(&checked.c_params));
        text.push_str(&checked.derives.digest());
        let sets = [&checked.pinned, &checked.located, &checked.integration];
        for set in sets {
            let mut items: Vec<&String> = set.iter().collect();
            items.sort();
            text.push_str(&format!("{items:?}\n"));
        }
        // The types used, a set whatever order the checker found them in.
        let mut used: Vec<String> = checked.used.iter().map(|t| format!("{t:?}")).collect();
        used.sort();
        text.push_str(&format!(
            "{:?} {used:?} {:?} {} {}\n",
            checked.consts, checked.tests, checked.library, checked.uses_tasks
        ));
        // Offsets inside the checker's tables are only for its messages;
        // codegen names what they point at by the symbols in each key.
        let text = without_spans(&text);
        ProgramPart(fnv1a_128(
            text.bytes().chain(declarations.0.iter().copied()),
        ))
    }
}

/// `map`'s entries, one per line, in the keys' order.
fn sorted<K: std::fmt::Debug + Ord, V: std::fmt::Debug>(map: &HashMap<K, V>) -> String {
    let mut entries: Vec<(&K, &V)> = map.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
        .iter()
        .map(|(k, v)| format!("{k:?} {v:?}\n"))
        .collect()
}

/// `text` with every `Span { start: …, end: … }` left out.
fn without_spans(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("Span { start: ") {
        out.push_str(&rest[..at]);
        match rest[at..].find(" }") {
            Some(end) => rest = &rest[at + end + 2..],
            None => {
                rest = &rest[at..];
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Each body's digests, worked out once, when a key first needs them:
/// the whole body, and the signature its callers see.
pub(super) struct Digests<'a> {
    bodies: &'a [Body],
    index: HashMap<&'a str, usize>,
    names: &'a HashMap<String, String>,
    /// Each body's file's line breaks, hashed; every file's when the
    /// body belongs to no module.
    lines: Vec<u128>,
    full: Vec<OnceLock<u128>>,
    signature: Vec<OnceLock<u128>>,
}

impl<'a> Digests<'a> {
    /// The digests of `program`'s bodies, named as `shared` names them,
    /// the modules' files found by their `bases` among `sources`.
    pub(super) fn new(
        (program, shared): (&'a Program, &'a Shared),
        (modules, bases): (&[String], &[usize]),
        sources: &[ModuleSource],
    ) -> Digests<'a> {
        let line_starts = |text: &str| {
            let at: Vec<usize> = (text.bytes().enumerate())
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| i)
                .collect();
            fnv1a_128(format!("{} {at:?}", text.len()).bytes())
        };
        let file_lines: HashMap<&str, u128> = (modules.iter().zip(bases))
            .filter_map(|(m, base)| {
                let source = sources.iter().find(|s| s.base == *base)?;
                Some((m.as_str(), line_starts(source.text)))
            })
            .collect();
        let every = fnv1a_128(
            sources
                .iter()
                .flat_map(|s| line_starts(s.text).to_le_bytes()),
        );
        let main = modules.first().map_or("", String::as_str);
        let lines = (program.iter())
            .map(|b| {
                // A body named for another after a `$kind.` is in that
                // one's module (`$const.geo.SIDES`, `$ref.geo.area`).
                let made = matches!(b.origin, crate::mir::Origin::Made);
                let from = match b.name.split_once('.') {
                    Some((kind, rest))
                        if kind.starts_with('$') && module_of(modules, &b.name).is_none() =>
                    {
                        rest
                    }
                    _ => b.name.as_str(),
                };
                match (module_of(modules, from), made) {
                    (Some(m), _) => file_lines.get(m).copied().unwrap_or(every),
                    (None, true) => every,
                    (None, false) => file_lines.get(main).copied().unwrap_or(every),
                }
            })
            .collect();
        let n = program.len();
        Digests {
            bodies: program,
            index: (program.iter().enumerate())
                .map(|(i, b)| (b.name.as_str(), i))
                .collect(),
            names: &shared.names,
            lines,
            full: (0..n).map(|_| OnceLock::new()).collect(),
            signature: (0..n).map(|_| OnceLock::new()).collect(),
        }
    }

    /// Body `name`'s digest, whole when `defined`, else its signature;
    /// `None` if the program has no such body now.
    fn of(&self, name: &str, defined: bool) -> Option<u128> {
        let &i = self.index.get(name)?;
        let body = &self.bodies[i];
        let symbol = &self.names[name];
        Some(if defined {
            *self.full[i].get_or_init(|| {
                let text = format!("{symbol}\n{:x}\n{body:?}", self.lines[i]);
                fnv1a_128(text.bytes())
            })
        } else {
            *self.signature[i].get_or_init(|| {
                let params = &body.locals[..=body.params as usize];
                let text = format!(
                    "{symbol}\n{params:?}\n{:?}\n{:?}\n{:?}\n{:?}",
                    body.mutable, body.owned, body.env, body.origin
                );
                fnv1a_128(text.bytes())
            })
        })
    }
}

/// `plan`'s key, over `deps` as recorded when its object was made; `None`
/// when one of them is no longer a body, so the unit must be made again.
pub(super) fn key(
    part: &ProgramPart,
    plan: &UnitPlan,
    deps: &[Dep],
    digests: &Digests,
) -> Option<u128> {
    let mut home: Vec<&String> = plan.home.iter().collect();
    home.sort();
    let mut text = format!("{:032x} {} {}\n{home:?}\n", part.0, plan.name, plan.main);
    for dep in deps {
        let digest = digests.of(&dep.name, dep.defined)?;
        let kind = if dep.defined { 'd' } else { 's' };
        text.push_str(&format!("{kind} {} {digest:032x}\n", dep.name));
    }
    Some(fnv1a_128(text.bytes()))
}

/// The bodies `module`, a lowered unit, defines or declares, by the
/// symbols `by_symbol` maps back to them, in name order.
pub(super) fn deps_of(module: &Module<'_>, by_symbol: &HashMap<String, String>) -> Vec<Dep> {
    let mut deps: Vec<Dep> = (module.get_functions())
        .filter_map(|f| {
            let name = by_symbol.get(f.get_name().to_str().ok()?)?;
            Some(Dep {
                name: name.clone(),
                defined: f.count_basic_blocks() > 0,
            })
        })
        .collect();
    deps.sort();
    deps
}

/// 128-bit FNV-1a of `bytes`.
pub(super) fn fnv1a_128(bytes: impl IntoIterator<Item = u8>) -> u128 {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    bytes.into_iter().fold(OFFSET, |hash, byte| {
        (hash ^ u128::from(byte)).wrapping_mul(PRIME)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_left_out_and_everything_else_kept() {
        let text = "Impl { key: \"Shape\", span: Span { start: 10, end: 20 } } 7";
        assert_eq!(without_spans(text), "Impl { key: \"Shape\", span:  } 7");
    }

    #[test]
    fn fnv1a_128_matches_its_published_value() {
        assert_eq!(
            fnv1a_128(*b"a"),
            0xd228cb696f1a8caf78912b704e4a8964,
            "FNV-1a 128 of \"a\""
        );
    }
}
