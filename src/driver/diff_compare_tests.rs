//! Tests.

use super::{Change, Kind, compare};
use crate::driver::diff_identity::tests::shop_side;

/// The changes from package `shop` with modules `old` to one with `new`.
fn changes(old: &[(&str, &str)], new: &[(&str, &str)]) -> Vec<Change> {
    let (a, af) = shop_side(old);
    let (b, bf) = shop_side(new);
    compare(&a, &b, &af, &bf)
}

/// Each change as `(word or kind, key)`.
fn kinds(found: &[Change]) -> Vec<(Kind, &str)> {
    found
        .iter()
        .map(|c| (c.kind.clone(), c.key.as_str()))
        .collect()
}

#[test]
fn an_unchanged_package_has_no_changes() {
    let files = [("m.la", "public fun f(x: i64): i64 = x + 1;\n")];
    assert!(changes(&files, &files).is_empty());
}

#[test]
fn added_removed_signature_and_body() {
    let old = [(
        "m.la",
        "public fun gone(): i64 = 1;\npublic fun sig(x: i64): i64 = x;\npublic fun body(): i64 = 1;\n",
    )];
    let new = [(
        "m.la",
        "public fun sig(x: i32): i32 = x;\npublic fun body(): i64 = 2;\npublic fun fresh(): bool = true;\n",
    )];
    assert_eq!(
        kinds(&changes(&old, &new)),
        [
            (Kind::Body, "shop.m.body"),
            (Kind::Added, "shop.m.fresh"),
            (Kind::Removed, "shop.m.gone"),
            (Kind::Signature, "shop.m.sig"),
        ]
    );
}

#[test]
fn a_definition_renamed_or_moved_is_paired() {
    let old = [
        ("a.la", "public fun trim(s: string): string = s;\n"),
        ("b.la", "public fun one(): i64 = 1;\n"),
    ];
    let new = [
        ("a.la", "public fun strip(s: string): string = s;\n"),
        ("c.la", "public fun one(): i64 = 1;\n"),
    ];
    assert_eq!(
        kinds(&changes(&old, &new)),
        [
            (Kind::Renamed("shop.a.strip".into()), "shop.a.trim"),
            (Kind::Moved("shop.c.one".into()), "shop.b.one"),
        ]
    );
}

#[test]
fn a_pair_that_isnt_the_only_one_is_added_and_removed() {
    let old = [(
        "m.la",
        "public fun a(): i64 = 1;\npublic fun b(): i64 = 1;\n",
    )];
    let new = [(
        "m.la",
        "public fun c(): i64 = 1;\npublic fun d(): i64 = 1;\n",
    )];
    assert_eq!(
        kinds(&changes(&old, &new)),
        [
            (Kind::Removed, "shop.m.a"),
            (Kind::Removed, "shop.m.b"),
            (Kind::Added, "shop.m.c"),
            (Kind::Added, "shop.m.d"),
        ]
    );
}

#[test]
fn effects_reached_through_a_callee_are_reported() {
    let old = [(
        "m.la",
        "public fun say(c: Console) {}\npublic fun greet(c: Console) { say(c); }\n",
    )];
    let new = [(
        "m.la",
        "public fun say(c: Console) { c.println(\"hi\"); }\npublic fun greet(c: Console) { say(c); }\n",
    )];
    let found = changes(&old, &new);
    assert_eq!(
        kinds(&found),
        [(Kind::Effects, "shop.m.greet"), (Kind::Body, "shop.m.say")]
    );
    assert!(
        found
            .iter()
            .all(|c| c.effects.iter().any(|(gained, _)| *gained))
    );
}
