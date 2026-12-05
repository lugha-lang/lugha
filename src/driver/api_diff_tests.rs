//! How `lughac api --check` words and weighs each kind of change.

use super::{Change, HEADER, Impact, needed, parse};
use crate::modules::version::Version;

/// The changes from the items `old` to `new` of module `geo`.
fn diff(old: &[&str], new: &[&str]) -> Vec<(Impact, String)> {
    let file = |items: &[&str]| {
        let lines: Vec<String> = items.iter().map(|l| format!("  {l}")).collect();
        format!(
            "{HEADER}\npackage geo 1.2.0\n\nmodule geo\n{}\n",
            lines.join("\n")
        )
    };
    let old = parse(&file(old)).expect("a lugha.api");
    let new = parse(&file(new)).expect("a lugha.api");
    super::changes(&old, &new, "geo")
        .into_iter()
        .map(|Change { impact, text }| (impact, text))
        .collect()
}

fn version(text: &str) -> Version {
    Version::parse(text).expect("a version")
}

#[test]
fn a_file_of_another_format_is_refused() {
    assert!(parse("lugha-api 2\n").is_none());
    assert!(parse("").is_none());
    let read = parse(&format!("{HEADER}\npackage geo 1.2.0\n")).expect("read");
    assert_eq!(read.version, Some(version("1.2.0")));
}

#[test]
fn removing_or_changing_an_item_is_breaking() {
    assert_eq!(
        diff(&["fun area(i64, i64): i64"], &[]),
        [(
            Impact::Breaking,
            "geo.area was removed: code that uses it no longer compiles".into()
        )]
    );
    assert_eq!(
        diff(&["fun area(i64, i64): i64"], &["fun area(f64, f64): f64"]),
        [(
            Impact::Breaking,
            "geo.area changed from `fun area(i64, i64): i64` to `fun area(f64, f64): f64`: \
             code that uses it may no longer compile"
                .into()
        )]
    );
    assert_eq!(
        diff(
            &["fun biggest<T: Eq>(T[]): T"],
            &["fun biggest<T: Ord>(T[]): T"]
        )[0]
        .0,
        Impact::Breaking
    );
    assert_eq!(
        diff(
            &["method Counter.get(self): i64"],
            &["method Counter.get(mut self): i64"]
        )[0]
        .0,
        Impact::Breaking
    );
    let gone = diff(&["impl Eq for geo.P"], &[]);
    assert_eq!(
        gone[0].1,
        "impl Eq for geo.P was removed: code that uses it no longer compiles"
    );
    let unexported = diff(&["re-export Square from geo.shapes"], &[]);
    assert_eq!(unexported[0].0, Impact::Breaking);
}

#[test]
fn adding_an_item_is_minor() {
    assert_eq!(
        diff(&[], &["fun cube(i64): i64"]),
        [(Impact::Minor, "geo.cube was added".into())]
    );
    assert_eq!(diff(&[], &["impl Eq for geo.P"])[0].0, Impact::Minor);
    assert_eq!(
        diff(&[], &["extern type Handle"])[0].1,
        "geo.Handle was added"
    );
}

#[test]
fn enum_variants_added_or_removed_break_matches() {
    assert_eq!(
        diff(
            &["enum Shape { Circle(f64), Square(f64) }"],
            &["enum Shape { Circle(f64), Square(f64), Triangle(f64) }"]
        ),
        [(
            Impact::Breaking,
            "geo.Shape gained variant Triangle(f64): an exhaustive `match` on it no longer compiles"
                .into()
        )]
    );
    assert_eq!(
        diff(
            &["enum Shape { Circle(f64), Square(f64) }"],
            &["enum Shape { Circle(f64) }"]
        )[0]
        .1,
        "geo.Shape lost variant Square(f64): code that names it no longer compiles"
    );
}

#[test]
fn struct_fields_break_literals_unless_some_are_hidden() {
    let added = diff(
        &["struct Point { x: f64, y: f64 }"],
        &["struct Point { x: f64, y: f64, z: f64 }"],
    );
    assert_eq!(
        added,
        [(
            Impact::Breaking,
            "geo.Point gained field z: f64: its literals outside geo no longer compile".into()
        )]
    );
    let hidden = diff(
        &["struct Account { id: i64, .. }"],
        &["struct Account { id: i64, owner: string, .. }"],
    );
    assert_eq!(
        hidden,
        [(
            Impact::Minor,
            "geo.Account gained public field owner: string".into()
        )]
    );
    let lost = diff(
        &["struct Point { x: f64, y: f64 }"],
        &["struct Point { x: f64, .. }"],
    );
    let impacts: Vec<Impact> = lost.iter().map(|c| c.0).collect();
    assert_eq!(impacts, [Impact::Breaking, Impact::Breaking]);
    assert_eq!(
        lost[1].1,
        "geo.Point lost public field y: code that uses it no longer compiles"
    );
    let retyped = diff(&["struct Point { x: f64 }"], &["struct Point { x: i64 }"]);
    assert_eq!(retyped[0].0, Impact::Breaking);
}

#[test]
fn interface_items_need_a_default_to_be_minor() {
    let old = ["interface Shape { fun area(self): f64 }"];
    assert_eq!(
        diff(
            &old,
            &["interface Shape { fun area(self): f64; default fun twice(self): f64 }"]
        ),
        [(
            Impact::Minor,
            "geo.Shape gained item twice, with a default".into()
        )]
    );
    assert_eq!(
        diff(
            &old,
            &["interface Shape { fun area(self): f64; fun perimeter(self): f64 }"]
        ),
        [(
            Impact::Breaking,
            "geo.Shape gained item perimeter without a default: \
             its implementations outside geo no longer compile"
                .into()
        )]
    );
    assert_eq!(diff(&old, &["interface Shape {}"])[0].0, Impact::Breaking);
}

#[test]
fn the_version_needed_steps_one_place_down_below_one() {
    assert_eq!(needed(version("1.2.0"), Impact::Breaking), version("2.0.0"));
    assert_eq!(needed(version("1.2.3"), Impact::Minor), version("1.3.0"));
    assert_eq!(needed(version("0.3.1"), Impact::Breaking), version("0.4.0"));
    assert_eq!(needed(version("0.3.1"), Impact::Minor), version("0.3.2"));
    assert_eq!(needed(version("1.2.0"), Impact::None), version("1.2.0"));
}
