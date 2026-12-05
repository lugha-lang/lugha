//! A workspace's members over the fake `git`: one lock beside the
//! workspace, other members' entries kept, and a fresh resolve taking a
//! tag every member accepts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{GEO, Mode, Repo, build, codes, commit, geo, temp};

const DOTS: &str = "file:///repos/dots";

/// `geo`, and `dots` with tags 0.1.0, 0.1.5 and 0.2.0 (commits 4, 5, 6).
fn repos() -> HashMap<String, Repo> {
    let dots = |n: &'static str| vec![("dots.la", n), ("lib.la", "public import dots;\n")];
    let mut repo = Repo::new();
    repo.insert("0.1.0", (commit(4), dots("public fun n(): i64 = 10;\n")));
    repo.insert("0.1.5", (commit(5), dots("public fun n(): i64 = 15;\n")));
    repo.insert("0.2.0", (commit(6), dots("public fun n(): i64 = 20;\n")));
    let mut all = geo();
    all.insert(DOTS.to_string(), repo);
    all
}

/// A workspace with members `a` and `b`, each a program listing these
/// git entries (`name = "requirement"` with the URL `GEO` for `geo`,
/// `DOTS` for `dots`) and importing the first.
fn workspace(a: &[(&str, &str)], b: &[(&str, &str)]) -> PathBuf {
    let root = temp();
    std::fs::write(
        root.join("lugha.toml"),
        "[workspace]\nmembers = [\"a\", \"b\"]\n",
    )
    .unwrap();
    for (member, entries) in [("a", a), ("b", b)] {
        let dir = root.join(member);
        std::fs::create_dir_all(&dir).unwrap();
        let mut manifest = String::from("[packages]\n");
        for (name, req) in entries {
            let url = if *name == "geo" { GEO } else { DOTS };
            manifest.push_str(&format!(
                "{name} = {{ git = \"{url}\", version = \"{req}\" }}\n"
            ));
        }
        std::fs::write(dir.join("lugha.toml"), manifest).unwrap();
        let first = entries.first().map_or("geo", |(n, _)| n);
        std::fs::write(
            dir.join("main.la"),
            format!("import {first};\nfun main() {{}}\n"),
        )
        .unwrap();
    }
    root
}

/// Builds member `m` and writes the lock where the build says.
fn build_member(root: &Path, m: &str, cache: &Path, mode: Mode) -> crate::modules::Loaded {
    let (loaded, _) = build(&root.join(m), cache, repos(), mode);
    if let Some(text) = &loaded.lock {
        std::fs::write(loaded.lock_folder.join("lugha.lock"), text).unwrap();
    }
    loaded
}

#[test]
fn members_share_one_lock_and_keep_each_others_entries() {
    let (root, cache) = (workspace(&[("geo", "1")], &[("dots", "0.1")]), temp());
    let a = build_member(&root, "a", &cache, Mode::default());
    assert!(codes(&a).is_empty(), "{:?}", a.diagnostics);
    assert_eq!(a.lock_folder, root);
    let b = build_member(&root, "b", &cache, Mode::default());
    assert!(codes(&b).is_empty(), "{:?}", b.diagnostics);
    let lock = std::fs::read_to_string(root.join("lugha.lock")).unwrap();
    assert!(
        lock.contains(&commit(2)) && lock.contains(&commit(5)),
        "{lock}"
    );
    assert!(!root.join("a/lugha.lock").exists() && !root.join("b/lugha.lock").exists());
    // `a` again, offline: everything it needs is locked, and `b`'s entry stays.
    let offline = Mode {
        offline: true,
        update: false,
    };
    let again = build_member(&root, "a", &cache, offline);
    assert!(
        codes(&again).is_empty() && again.lock.is_none(),
        "{:?}",
        again.lock
    );
    // An update from `a` re-resolves `geo` and keeps `dots`.
    let update = Mode {
        offline: false,
        update: true,
    };
    let updated = build_member(&root, "a", &cache, update);
    assert!(codes(&updated).is_empty(), "{:?}", updated.diagnostics);
    let lock = std::fs::read_to_string(root.join("lugha.lock")).unwrap();
    assert!(lock.contains(&commit(5)), "{lock}");
}

#[test]
fn a_fresh_resolve_takes_a_tag_every_member_accepts() {
    let root = workspace(&[("dots", "0")], &[("dots", "0.1")]);
    let a = build_member(&root, "a", &temp(), Mode::default());
    assert!(codes(&a).is_empty(), "{:?}", a.diagnostics);
    let lock = a.lock.expect("a new lock");
    assert!(lock.contains("version = \"0.1.5\""), "not 0.2.0: {lock}");
}

#[test]
fn no_tag_for_every_member_is_e0325_naming_them() {
    let root = workspace(&[("dots", "0.2")], &[("dots", "0.1")]);
    let a = build_member(&root, "a", &temp(), Mode::default());
    assert_eq!(codes(&a), ["E0325"]);
    let help = a.diagnostics[0].help.as_deref().unwrap_or("");
    assert!(
        help.contains(">= 0.2.0, < 0.3.0 here")
            && help.contains(">= 0.1.0, < 0.2.0 for member `b`"),
        "{help}"
    );
}
