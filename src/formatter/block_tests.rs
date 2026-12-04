//! Multiline strings, raw ones too: written as they are, their later lines moving with
//! the line they start on.

use super::format;

fn check(src: &str, want: &str) {
    let out = format(src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
    assert_eq!(out, want);
    let again = format(want).unwrap_or_else(|e| panic!("{want:?}: {e}"));
    assert_eq!(again, want, "not idempotent");
}

#[test]
fn a_formatted_block_is_unchanged() {
    let src = "fun f(): string {\n    let s = \"\"\"sql\n        SELECT 1\n\n          FROM t\n        \"\"\";\n    s\n}\n";
    check(src, src);
}

#[test]
fn a_block_moves_with_its_line() {
    check(
        "fun f(): string {\nlet s = \"\"\"\n    a\n      b\n    \"\"\";\ns\n}\n",
        "fun f(): string {\n    let s = \"\"\"\n        a\n          b\n        \"\"\";\n    s\n}\n",
    );
    check(
        "fun f(): string {\n            let s = \"\"\"\n                a\n            \"\"\";\n            s\n}\n",
        "fun f(): string {\n    let s = \"\"\"\n        a\n    \"\"\";\n    s\n}\n",
    );
}

#[test]
fn a_block_never_moves_left_past_its_text() {
    check(
        "fun f(): string {\n        let s = \"\"\"\n  a\n  \"\"\";\n        s\n}\n",
        "fun f(): string {\n    let s = \"\"\"\na\n\"\"\";\n    s\n}\n",
    );
}

#[test]
fn blank_lines_stay_empty() {
    check(
        "fun f(): string {\nlet s = \"\"\"\n    a\n      \n    b\n    \"\"\";\ns\n}\n",
        "fun f(): string {\n    let s = \"\"\"\n        a\n\n        b\n        \"\"\";\n    s\n}\n",
    );
}

#[test]
fn a_block_in_a_call_keeps_the_call_on_its_line() {
    let src = "fun f(db: Db, n: i64) {\n    db.query(\"\"\"sql\n        SELECT a WHERE b = ?\n        \"\"\", [n]);\n}\n";
    check(src, src);
}

#[test]
fn a_format_template_block_moves_too() {
    check(
        "fun f(): string {\nformat(\"\"\"\n    {} items\n    \"\"\", 3)\n}\n",
        "fun f(): string {\n    format(\"\"\"\n        {} items\n        \"\"\", 3)\n}\n",
    );
}

#[test]
fn a_raw_block_moves_as_a_block_does() {
    check(
        "fun f(): string {\nlet s = r#\"\"\"json\n    {\"a\": \"\\n\"} \\\n    \"\"\"#;\ns\n}\n",
        "fun f(): string {\n    let s = r#\"\"\"json\n        {\"a\": \"\\n\"} \\\n        \"\"\"#;\n    s\n}\n",
    );
}

#[test]
fn a_raw_string_is_copied_as_written() {
    let src = "fun f(): string {\n    r#\"a\\d{2} \"q\"\"#\n}\n";
    check(src, src);
}
