//! Splitting a program's bodies into units compiled apart: one per module
//! of the program's own (each `.la` file), and the prelude and std shared
//! among a few more, so the units build on several threads and an
//! unchanged unit's object can be reused.
//!
//! A plain function, its owning instance, and the closures and wrappers
//! written in it, are defined in its module's unit alone. A body
//! belonging to no one module, a generic instance, a body the MIR made
//! for itself, is copied into each unit that uses it
//! (`codegen::unit_link`), so a unit's code depends only on what it uses,
//! not on who else does.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::mir::{Body, Origin, Program};

/// Where a body is defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// In the unit of the module whose key starts this function key.
    Home(String),
    /// In every unit that uses it.
    Copied,
}

/// One unit: the bodies defined there and nowhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnitPlan {
    /// The module's key (`geo.shapes`, `$prelude`), or `main` for the
    /// main module's: the unit's name where its object is kept.
    pub name: String,
    /// The bodies defined only here, by name.
    pub home: HashSet<String>,
    /// The main module's unit: it also holds the C entries, the constants
    /// and the interface tables.
    pub main: bool,
    /// The bodies no unit owns, which each unit using one copies; shared
    /// by every unit of the program.
    pub copied: Arc<HashSet<String>>,
}

/// Where `body` is defined, `bodies` giving the bodies it is written in.
pub(crate) fn place(body: &Body, bodies: &HashMap<&str, &Body>) -> Place {
    match &body.origin {
        // A plain function's owning instance changes with the function,
        // so it lives beside it; an instance of a generic is copied.
        Origin::Instance { instance, .. } => match instance.args.is_empty() {
            true => Place::Home(instance.key.clone()),
            false => Place::Copied,
        },
        // A closure or a function's value goes where its function goes.
        Origin::Closure(outer, _) | Origin::Ref(outer) => match bodies.get(outer.as_str()) {
            Some(outer) => place(outer, bodies),
            None => Place::Home(outer.clone()),
        },
        Origin::Variant(..) | Origin::Made => Place::Copied,
    }
}

/// `program`'s units, given each module's key with the main module's
/// first; in name order after the main unit, so builds come out alike.
pub(crate) fn split(modules: &[String], program: &Program) -> Vec<UnitPlan> {
    let bodies: HashMap<&str, &Body> = program.iter().map(|b| (b.name.as_str(), b)).collect();
    let placed: Vec<(&str, Place)> = (program.iter())
        .map(|b| (b.name.as_str(), place(b, &bodies)))
        .collect();
    split_placed(modules, &placed)
}

/// [`split`] over bodies already placed.
fn split_placed(modules: &[String], placed: &[(&str, Place)]) -> Vec<UnitPlan> {
    let main = modules.first().map_or("", String::as_str);
    let copied: Arc<HashSet<String>> = Arc::new(
        (placed.iter())
            .filter(|(_, place)| *place == Place::Copied)
            .map(|(name, _)| (*name).to_string())
            .collect(),
    );
    let mut units: Vec<UnitPlan> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut unit_of = |module: &str, units: &mut Vec<UnitPlan>| -> usize {
        let is_main = module == main;
        let name = match (is_main, library_group(module)) {
            (true, _) => "main".to_string(),
            (false, Some(group)) => group,
            (false, None) => module.to_string(),
        };
        *at.entry(name.clone()).or_insert_with(|| {
            units.push(UnitPlan {
                name,
                home: HashSet::new(),
                main: is_main,
                copied: Arc::clone(&copied),
            });
            units.len() - 1
        })
    };
    // The main unit exists even when only copied bodies reach it.
    unit_of(main, &mut units);
    for (name, place) in placed {
        if let Place::Home(key) = place {
            let module = module_of(modules, key).unwrap_or(main);
            let i = unit_of(module, &mut units);
            units[i].home.insert((*name).to_string());
        }
    }
    units[1..].sort_by(|a, b| a.name.cmp(&b.name));
    units
}

/// The module whose key is the longest one starting `key` and followed
/// by a dot; `None` for the main module's own keys, which have no prefix.
/// How many units the prelude and std modules share.
const LIBRARY_GROUPS: u64 = 8;

/// The unit a prelude or std `module` goes to, `$lib<n>`, by its name
/// alone, so it is the same whatever else a program loads; `None` for a
/// program's own module. They change only with lughac, so grouping them
/// costs no reuse, and each unit repeats some setup, so fewer is faster.
fn library_group(module: &str) -> Option<String> {
    let library =
        module == crate::modules::PRELUDE_PATH || module == "std" || module.starts_with("std.");
    let hash = (module.bytes()).fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    library.then(|| format!("$lib{}", hash % LIBRARY_GROUPS))
}

pub(crate) fn module_of<'a>(modules: &'a [String], key: &str) -> Option<&'a str> {
    (modules.iter())
        .filter(|m| !m.is_empty())
        .filter(|m| key.len() > m.len() && key.starts_with(m.as_str()))
        .filter(|m| key.as_bytes()[m.len()] == b'.')
        .max_by_key(|m| m.len())
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modules() -> Vec<String> {
        [
            "",
            "geo",
            "geo.shapes",
            "$prelude",
            "std.json",
            "std.$http_limits",
        ]
        .map(String::from)
        .to_vec()
    }

    fn home(key: &str) -> Place {
        Place::Home(key.to_string())
    }

    fn names(unit: &UnitPlan) -> Vec<&str> {
        let mut names: Vec<&str> = unit.home.iter().map(String::as_str).collect();
        names.sort();
        names
    }

    #[test]
    fn a_body_goes_to_its_modules_unit_by_the_longest_key() {
        let placed = [
            ("main", home("main")),
            ("geo.shapes.area", home("geo.shapes.area")),
            ("geo.origin", home("geo.origin")),
            (
                "$prelude.Display@i64.show",
                home("$prelude.Display@i64.show"),
            ),
        ];
        let units = split_placed(&modules(), &placed);
        let by_name: Vec<(&str, Vec<&str>)> =
            units.iter().map(|u| (u.name.as_str(), names(u))).collect();
        let prelude = library_group("$prelude").expect("the prelude is grouped");
        let mut expected = vec![
            ("main", vec!["main"]),
            (prelude.as_str(), vec!["$prelude.Display@i64.show"]),
            ("geo", vec!["geo.origin"]),
            ("geo.shapes", vec!["geo.shapes.area"]),
        ];
        expected[1..].sort();
        assert_eq!(by_name, expected);
        assert!(units[0].main && units[1..].iter().all(|u| !u.main));
    }

    #[test]
    fn copied_bodies_have_no_home() {
        let placed = [
            ("main", home("main")),
            ("geo.shapes.biggest<i64>", Place::Copied),
        ];
        let units = split_placed(&modules(), &placed);
        assert_eq!(units.len(), 1);
        assert_eq!(names(&units[0]), ["main"]);
        assert!(units[0].copied.contains("geo.shapes.biggest<i64>"));
        assert!(!units[0].copied.contains("main"));
    }

    #[test]
    fn a_key_only_sharing_a_modules_start_is_not_in_it() {
        assert_eq!(module_of(&modules(), "geometry.area"), None);
        assert_eq!(module_of(&modules(), "geo.shapes"), Some("geo"));
        assert_eq!(module_of(&modules(), "main"), None);
    }

    #[test]
    fn instances_are_copied_and_plain_functions_and_their_own_bodies_stay_home() {
        let program = crate::mir::test_util::bodies(
            "fun twice<T>(x: T): T[] = [x, x];\n\
             fun add(a: i64): i64 {\n    let f = fun(b: i64): i64 = a + b;\n    f(1)\n}\n\
             fun keep(xs: i64[]): i64[] = xs;\n\
             fun main() {\n    let xs = twice(3);\n    let y = add(xs[0]);\n    let k = keep([1]);\n}\n",
        );
        let bodies: HashMap<&str, &Body> = program.iter().map(|b| (b.name.as_str(), b)).collect();
        let place_of = |name: &str| place(bodies[name], &bodies);
        assert_eq!(place_of("add"), home("add"));
        assert_eq!(place_of("add.0"), home("add"));
        assert_eq!(place_of("twice<i64>"), Place::Copied);
        // A plain function's owning instance lives beside it.
        assert_eq!(place_of("keep.$own"), home("keep"));
    }

    #[test]
    fn the_prelude_and_std_share_a_few_fixed_units_and_a_programs_modules_dont() {
        for module in ["$prelude", "std", "std.json", "std.$http_limits"] {
            let group = library_group(module).expect("a library module is grouped");
            assert_eq!(library_group(module), Some(group.clone()), "by name alone");
            let n: u64 = group.strip_prefix("$lib").unwrap().parse().unwrap();
            assert!(n < LIBRARY_GROUPS);
        }
        assert_eq!(library_group("geo"), None);
        assert_eq!(library_group("stdlib.x"), None);
        let placed = [
            ("main", home("main")),
            ("std.json.parse", home("std.json.parse")),
            ("std.$http_limits.limits", home("std.$http_limits.limits")),
        ];
        let units = split_placed(&modules(), &placed);
        let homed: usize = units.iter().map(|u| u.home.len()).sum();
        assert_eq!(homed, 3);
        assert!(
            units
                .iter()
                .all(|u| u.name == "main" || u.name.starts_with("$lib"))
        );
    }
}
