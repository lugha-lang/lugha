//! Tests.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use super::{Definition, definitions};
use crate::check::facts::FunctionFacts;
use crate::driver::pipeline;
use crate::modules::fetch::Mode;

/// The definitions of package `shop`, whose module `shop.m` is `text`.
pub(crate) fn shop(text: &str) -> Vec<Definition> {
    shop_files(&[("m.la", text)])
}

/// The definitions of package `shop`, its modules `files` (names under `src/`).
pub(crate) fn shop_files(files: &[(&str, &str)]) -> Vec<Definition> {
    shop_side(files).0
}

/// [`shop_files`] with each function's facts, by key.
pub(crate) fn shop_side(
    files: &[(&str, &str)],
) -> (Vec<Definition>, BTreeMap<String, FunctionFacts>) {
    let root = PathBuf::from("/shop");
    let mut disk: HashMap<PathBuf, String> = files
        .iter()
        .map(|(name, text)| (root.join("src").join(name), (*text).to_string()))
        .collect();
    disk.insert(
        root.join("lugha.toml"),
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nsource = \"src\"\n".into(),
    );
    // A folder reads as one does from the disk.
    let mut read = |p: &Path| match disk.get(p) {
        Some(t) => Ok(t.clone().into_bytes()),
        None if disk.keys().any(|f| f.starts_with(p)) => {
            Err(std::io::Error::from(std::io::ErrorKind::IsADirectory))
        }
        None => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
    };
    let mut roots: Vec<PathBuf> = files
        .iter()
        .map(|(n, _)| root.join("src").join(n))
        .collect();
    roots.sort();
    let loaded = pipeline::loaded_all(
        &roots,
        Mode {
            offline: true,
            update: false,
        },
        &mut read,
        (false, false, true),
    );
    let Ok(loaded) = loaded else {
        panic!("the package loads")
    };
    let Ok(mut front) = pipeline::parse_loaded(loaded) else {
        panic!("the package parses")
    };
    pipeline::add_prelude(&mut front);
    let units = pipeline::units(&front.modules);
    let partial = crate::check::check_partial(&units);
    let errors: Vec<_> = partial
        .diagnostics
        .iter()
        // Checked as a program, a library lacks `main`: nothing the diff reads.
        .filter(|d| d.severity == crate::diagnostic::Severity::Error)
        .filter(|d| !d.message.contains("`main`"))
        .map(|d| d.message.clone())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let first = units.first().map(|u| u.path.join(".")).unwrap_or_default();
    let facts = crate::check::check_facts(&units)
        .map(|(f, _)| super::super::diff_compare::facts_by_key(f, &first))
        .unwrap_or_default();
    (definitions(&front.modules, &partial, "shop"), facts)
}

fn find<'a>(defs: &'a [Definition], key: &str) -> &'a Definition {
    let keys: Vec<&str> = defs.iter().map(|d| d.key.as_str()).collect();
    defs.iter()
        .find(|d| d.key == key)
        .unwrap_or_else(|| panic!("no {key} in {keys:?}"))
}

#[test]
fn keys_name_the_module_and_the_type() {
    let defs = shop(
        "public struct P { x: i64 }\n\
         impl P { public fun norm(self): i64 = self.x; }\n\
         interface Sized { fun size(self): i64; }\n\
         impl Sized for P { fun size(self): i64 = 1; }\n\
         const N: i64 = 3;\n\
         fun f(): i64 = N;\n",
    );
    let mut keys: Vec<(&str, &str)> = defs.iter().map(|d| (d.key.as_str(), d.kind)).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            ("shop.m.N", "const"),
            ("shop.m.P", "struct"),
            ("shop.m.P.norm", "method"),
            ("shop.m.P.size (Sized)", "method"),
            ("shop.m.Sized", "interface"),
            ("shop.m.f", "fun"),
        ]
    );
}

#[test]
fn renamed_locals_comments_and_layout_change_nothing() {
    let before =
        shop("fun area(w: i64, h: i64): i64 {\n    // the area\n    let s = w * h;\n    s\n}\n");
    let after =
        shop("fun area(width: i64,\n  height: i64): i64 { let all = width * height; all }\n");
    let (a, b) = (find(&before, "shop.m.area"), find(&after, "shop.m.area"));
    assert_eq!(a.signature, b.signature);
    assert_eq!(a.body, b.body);
}

#[test]
fn a_literal_or_a_callee_changes_the_body() {
    let base = "fun one(): i64 = 1;\nfun two(): i64 = 2;\n";
    let defs = |body: &str| shop(&format!("{base}fun f(): i64 = {body};\n"));
    let start = defs("one() + 1");
    let literal = defs("one() + 2");
    let callee = defs("two() + 1");
    let f = |d: &[Definition]| find(d, "shop.m.f").body.clone();
    assert_ne!(f(&start), f(&literal));
    assert_ne!(f(&start), f(&callee));
    assert_eq!(
        find(&start, "shop.m.f").signature,
        find(&callee, "shop.m.f").signature
    );
}

#[test]
fn a_type_changes_the_signature_but_not_the_body() {
    let a = shop("fun f(x: i64): i64 = x;\n");
    let b = shop("fun f(x: i32): i32 = x;\n");
    let (a, b) = (find(&a, "shop.m.f"), find(&b, "shop.m.f"));
    assert_ne!(a.signature, b.signature);
    assert_eq!(a.body, b.body);
}

#[test]
fn recursion_reads_the_same_under_another_name() {
    let a = shop("fun count(n: i64): i64 = if n == 0 { 0 } else { count(n - 1) };\n");
    let b = shop("fun tally(n: i64): i64 = if n == 0 { 0 } else { tally(n - 1) };\n");
    assert_eq!(find(&a, "shop.m.count").body, find(&b, "shop.m.tally").body);
}
