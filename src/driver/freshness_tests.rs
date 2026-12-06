//! A build's fingerprint: what changes it, and keeping it beside the output.

use std::path::{Path, PathBuf};

use super::{Print, forget, fresh, keep, print_file};
use crate::driver::source::Source;

fn print_of(text: &str, vars: &[(&str, &str)]) -> Print {
    let mut print = Print::default();
    print.add_sources(&Source::single("cmd/main.la", text));
    print.add("flags", b"O0 x86-64");
    print.add_env(vars.iter().map(|(n, v)| (n.to_string(), v.to_string())));
    print
}

/// A fresh folder of the system's temp folder, removed by the caller.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lughac-fresh-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    dir
}

#[test]
fn equal_inputs_give_equal_prints() {
    assert_eq!(
        print_of("fun main() {}", &[]),
        print_of("fun main() {}", &[])
    );
}

#[test]
fn a_changed_source_or_flag_changes_the_print() {
    let base = print_of("fun main() {}", &[]);
    assert_ne!(base, print_of("fun main() { }", &[]));
    let mut other = Print::default();
    other.add_sources(&Source::single("cmd/main.la", "fun main() {}"));
    other.add("flags", b"O2 x86-64");
    assert_ne!(base.text(), other.text());
}

#[test]
fn build_variables_count_and_runtime_ones_dont() {
    let base = print_of("x", &[("LUGHA_WORKERS", "1"), ("HOME", "/h")]);
    assert_eq!(base, print_of("x", &[]));
    assert_ne!(base, print_of("x", &[("LUGHA_CC", "clang")]));
    assert_ne!(base, print_of("x", &[("LUGHA_RC_CHECK", "1")]));
    assert_ne!(
        base,
        print_of("x", &[("LUGHA_LIBS_X86_64_UNKNOWN_LINUX_GNU", "/l")])
    );
    assert_ne!(base, print_of("x", &[("PKG_CONFIG_PATH", "/p")]));
}

#[test]
fn the_text_names_each_input() {
    let text = print_of("x", &[("LUGHA_CC", "cc")]).text();
    let names: Vec<&str> = text.lines().map(|l| &l[17..]).collect();
    assert_eq!(names, ["source cmd/main.la", "flags", "env LUGHA_CC"]);
}

#[test]
fn kept_prints_make_a_build_fresh_until_forgotten() {
    let dir = scratch("keep");
    let output = dir.join("main");
    let print = print_of("x", &[]);
    assert!(!fresh(&output, &print), "no output yet");
    std::fs::write(&output, "exe").unwrap();
    assert!(!fresh(&output, &print), "no print kept yet");
    keep(&output, &print).unwrap();
    assert_eq!(print_file(&output), dir.join(".fingerprint/main"));
    assert!(fresh(&output, &print));
    assert!(!fresh(&output, &print_of("y", &[])));
    forget(&output).unwrap();
    assert!(!fresh(&output, &print));
    forget(&output).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_garbled_print_is_not_fresh() {
    let dir = scratch("garbled");
    let output = dir.join("main");
    std::fs::write(&output, "exe").unwrap();
    std::fs::create_dir_all(dir.join(".fingerprint")).unwrap();
    std::fs::write(dir.join(".fingerprint/main"), [0xff, 0xfe, b'\n']).unwrap();
    assert!(!fresh(&output, &print_of("x", &[])));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lughac_itself_is_an_input() {
    let mut print = Print::default();
    print.add_lughac();
    assert!(print.text().ends_with(" lughac\n"));
    assert!(Path::new(&std::env::current_exe().unwrap()).is_file());
}
