//! `LUGHA_COPY_REPORT=1`: the copies made because a write found its value
//! shared, listed at exit by the place of the write; nothing without it.

#[path = "common/cli.rs"]
mod cli;

use std::process::{Command, Output};

use cli::{TempDir, text};

/// Runs `main.la` through `lughac run`, the report on when `report`.
fn run(main: &str, report: bool) -> Output {
    let dir = TempDir::with(&[("main.la", main.as_bytes())]);
    let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
    command
        .args(["run", "main.la"])
        .current_dir(&dir.0)
        .env_remove("LUGHA_COPY_REPORT");
    if report {
        command.env("LUGHA_COPY_REPORT", "1");
    }
    command.output().expect("lughac runs")
}

const LEDGER: &str = "struct Ledger { records: i64[] }

impl Ledger {
    fun records(self): i64[] = self.records;
    fun add(mut self, x: i64) { self.records.push(x); }
}

fun main(console: Console) {
    let mut start: i64[] = [];
    for i in 0..1000 {
        start.push(i);
    }
    let mut books = Ledger { records: start };
    let mut seen = 0;
    for tick in 0..10 {
        let view = books.records();
        books.add(tick);
        seen += view.len;
    }
    console.println(seen);
}
";

#[test]
fn a_write_to_a_shared_array_is_reported_at_the_write() {
    let out = run(LEDGER, true);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "10045\n");
    assert_eq!(
        text(&out.stderr),
        "lugha: copies made by writes to shared values: 10, 10045 items\n  10 \u{d7} 10045 items  main.la:5:33\n"
    );
}

#[test]
fn without_the_variable_nothing_is_reported() {
    let out = run(LEDGER, false);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), "10045\n");
    assert_eq!(text(&out.stderr), "");
}

#[test]
fn a_share_that_ends_before_the_write_copies_nothing() {
    let main = LEDGER.replace(
        "let view = books.records();\n        books.add(tick);\n        seen += view.len;",
        "let n = books.records().len;\n        books.add(tick);\n        seen += n;",
    );
    let out = run(&main, true);
    assert_eq!(text(&out.stdout), "10045\n");
    assert_eq!(
        text(&out.stderr),
        "lugha: copies made by writes to shared values: 0, 0 items\n"
    );
}

#[test]
fn a_maps_copies_are_reported_at_the_programs_line() {
    let main = "fun main(console: Console) {
    let mut m: Map<i64, i64> = Map {};
    m[1] = 1;
    let kept = m;
    m[2] = 2;
    let mut s: Set<i64> = Set {};
    s.insert(1);
    let also = s;
    s.insert(2);
    console.println(\"{kept.len} {also.len}\");
}
";
    let out = run(main, true);
    let report = text(&out.stderr);
    assert_eq!(text(&out.stdout), "1 1\n");
    assert!(report.contains("main.la:5:5\n"), "{report}");
    assert!(report.contains("main.la:9:7\n"), "{report}");
    assert!(!report.contains("<prelude>"), "{report}");
}

#[test]
fn an_interface_value_written_while_shared_is_one_item() {
    let main = "interface Counter {
    fun bump(mut self);
    fun count(self): i64;
}

struct Tally { n: i64 }

impl Counter for Tally {
    fun bump(mut self) { self.n += 1; }
    fun count(self): i64 = self.n;
}

fun main(console: Console) {
    let mut c: Counter = Tally { n: 0 };
    let kept = c;
    c.bump();
    console.println(\"{kept.count()} {c.count()}\");
}
";
    let out = run(main, true);
    assert_eq!(text(&out.stdout), "0 1\n", "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stderr),
        "lugha: copies made by writes to shared values: 1, 1 items\n  1 \u{d7} 1 items  main.la:16:5\n"
    );
}

#[test]
fn more_than_twenty_places_list_twenty_and_a_count() {
    let mut main = String::from(
        "fun main(console: Console) {\n    let mut xs = [1, 2];\n    let mut seen = 0;\n",
    );
    // `k` read after the write, so it still shares `xs` there.
    for _ in 0..22 {
        main.push_str("    let k = xs;\n    xs[0] = k[1];\n    seen += k[0];\n");
    }
    main.push_str("    console.println(xs[0] + seen);\n}\n");
    let out = run(&main, true);
    let report = text(&out.stderr);
    assert!(
        report.starts_with("lugha: copies made by writes to shared values: 22, 44 items\n"),
        "{report}"
    );
    assert_eq!(report.lines().count(), 1 + 20 + 1, "{report}");
    assert!(
        report.ends_with("  \u{2026} and 2 more places\n"),
        "{report}"
    );
}

#[test]
fn a_panic_still_prints_the_report_after_the_programs_output() {
    let main = "fun main(console: Console) {
    let mut xs = [1, 2, 3];
    let kept = xs;
    xs[0] = 9;
    console.println(\"{kept[0]} {xs[0]}\");
    let empty: i64[] = [];
    console.println(empty[1]);
}
";
    let out = run(main, true);
    assert_eq!(out.status.code(), Some(101));
    assert_eq!(text(&out.stdout), "1 9\n");
    let report = text(&out.stderr);
    assert!(report.contains("lugha: copies made by writes to shared values: 1, 3 items\n  1 \u{d7} 3 items  main.la:4:5\n"), "{report}");
}

#[test]
fn a_helper_looping_over_a_fresh_iterator_copies_nothing() {
    let main = "fun main(console: Console) {
    let mut total = 0;
    for i in 0..1000 {
        total += [1, 2, i].iter().sum();
    }
    console.println(total);
}
";
    let out = run(main, true);
    assert_eq!(text(&out.stdout), "502500\n");
    assert_eq!(
        text(&out.stderr),
        "lugha: copies made by writes to shared values: 0, 0 items\n"
    );
}
