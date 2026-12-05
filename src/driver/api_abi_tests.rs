//! How `lughac api` groups C layouts by target, reads them back and says
//! what changed for C.

use super::{changes, layout_lines, parse, symbol};
use crate::codegen::{CLayout, Target};
use crate::driver::api_diff::Impact;

fn layout(size: u64, align: u64, fields: &[(&str, u64)]) -> CLayout {
    CLayout {
        size,
        align,
        fields: fields.iter().map(|(n, o)| (n.to_string(), *o)).collect(),
    }
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

/// `(impact, text)` of each change from section `old` to `new`.
fn diff(old: &str, new: &str) -> Vec<(Impact, String)> {
    changes(&parse(&lines(old)), &parse(&lines(new)))
        .into_iter()
        .map(|c| (c.impact, c.text))
        .collect()
}

const TARGETS: &str = "targets a64 arm32 win64";

#[test]
fn the_most_common_layout_names_no_targets() {
    let wide = layout(16, 8, &[("start", 0), ("end", 8)]);
    let narrow = layout(8, 4, &[("start", 0), ("end", 4)]);
    let each = [
        (Target::X86_64Linux, wide.clone()),
        (Target::Armv7Linux, narrow.clone()),
        (Target::Aarch64Linux, wide),
        (Target::Wasm32, narrow),
    ];
    assert_eq!(
        layout_lines("Span", &each[..3]),
        [
            "layout Span: 16 bytes, align 8; start at 0, end at 8",
            "layout Span on armv7-unknown-linux-gnueabihf: 8 bytes, align 4; start at 0, end at 4",
        ]
    );
    // A tie goes to the layout of the target lughac lists first.
    let tied = layout_lines("Span", &each);
    assert!(tied[0].starts_with("layout Span: 16 bytes"), "{tied:?}");
    assert!(
        tied[1].starts_with(
            "layout Span on armv7-unknown-linux-gnueabihf, wasm32-unknown-unknown: 8 bytes"
        ),
        "{tied:?}"
    );
}

#[test]
fn layouts_are_read_back_one_per_target() {
    let abi = parse(&lines(&format!(
        "{TARGETS}\n\
         export size_t span_len(Span)\n\
         struct Span {{ size_t start; size_t end; }}\n\
         layout Span: 16 bytes, align 8; start at 0, end at 8\n\
         layout Span on arm32: 8 bytes, align 4; start at 0, end at 4\n"
    )));
    assert_eq!(abi.targets.len(), 3);
    let at = |t: &str| abi.layouts[&("Span".to_string(), t.to_string())].clone();
    assert_eq!(at("a64"), "16 bytes, align 8; start at 0, end at 8");
    assert_eq!(at("win64"), "16 bytes, align 8; start at 0, end at 8");
    assert_eq!(at("arm32"), "8 bytes, align 4; start at 0, end at 4");
    let keys: Vec<&String> = abi.items.keys().collect();
    assert_eq!(keys, ["export span_len", "struct Span"]);
}

#[test]
fn an_exports_symbol_is_its_key() {
    assert_eq!(symbol("export size_t span_len(Span)"), "span_len");
    assert_eq!(symbol("export char *greet(const char *)"), "greet");
}

#[test]
fn exports_removed_or_changed_are_breaking_and_added_minor() {
    let old = format!("{TARGETS}\nexport int64_t area(int64_t, int64_t)\n");
    assert_eq!(
        diff(&old, TARGETS),
        [(
            Impact::Breaking,
            "C: export area was removed: C built against the old header no longer links or compiles"
                .into()
        )]
    );
    assert_eq!(
        diff(
            &old,
            &format!("{TARGETS}\nexport double area(double, double)\n")
        ),
        [(
            Impact::Breaking,
            "C: export area changed from `export int64_t area(int64_t, int64_t)` to \
             `export double area(double, double)`: C built against the old header calls it wrongly"
                .into()
        )]
    );
    let added = diff(
        &old,
        &format!("{TARGETS}\nexport int64_t area(int64_t, int64_t)\nexport void reset(void)\n"),
    );
    assert_eq!(added, [(Impact::Minor, "C: export reset was added".into())]);
}

#[test]
fn a_struct_fields_changes_are_each_named() {
    let old = format!("{TARGETS}\nstruct P {{ double x; double y; }}\n");
    let retyped = diff(
        &old,
        &format!("{TARGETS}\nstruct P {{ double x; float y; }}\n"),
    );
    assert_eq!(
        retyped,
        [(
            Impact::Breaking,
            "C: struct P's field `double y` is now `float y`: C built against the old header reads it wrongly"
                .into()
        )]
    );
    let moved = diff(
        &old,
        &format!("{TARGETS}\nstruct P {{ double y; double x; }}\n"),
    );
    assert_eq!(
        moved[0].1,
        "C: struct P's fields are in a new order: C built against the old header reads it wrongly"
    );
    let grown = diff(
        &old,
        &format!("{TARGETS}\nstruct P {{ double x; double y; double z; }}\n"),
    );
    assert_eq!(
        grown[0].1,
        "C: struct P gained field `double z`: C built against the old header reads it wrongly"
    );
}

#[test]
fn a_layout_change_names_only_the_targets_it_changed_on() {
    let old = format!(
        "{TARGETS}\nlayout S: 16 bytes, align 8; a at 0, b at 8\n\
         layout S on arm32: 8 bytes, align 4; a at 0, b at 4\n"
    );
    let new = format!("{TARGETS}\nlayout S: 16 bytes, align 8; a at 0, b at 8\n");
    assert_eq!(
        diff(&old, &new),
        [(
            Impact::Breaking,
            "C: S grew from 8 to 16 bytes (align 4 to 8) on arm32: \
             C built against the old header passes and reads it wrongly there"
                .into()
        )]
    );
    // Regrouped but the same on every target: no change.
    let regrouped = "targets a64 arm32 win64\n\
         layout S on a64, win64: 16 bytes, align 8; a at 0, b at 8\n\
         layout S: 8 bytes, align 4; a at 0, b at 4\n";
    assert!(diff(&old, regrouped).is_empty());
}

#[test]
fn a_target_in_one_file_only_is_no_change() {
    let old = "targets a64\nlayout S: 8 bytes, align 8; a at 0\n";
    let new = "targets a64 rv64\nlayout S: 8 bytes, align 8; a at 0\n\
               layout S on rv64: 4 bytes, align 4; a at 0\n";
    assert!(diff(old, new).is_empty());
}
