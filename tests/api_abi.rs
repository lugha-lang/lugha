//! `lughac api`'s `abi c` section: each export's C signature, what it
//! reaches, each layout on every target, and what `--check` says when they
//! change.

#[path = "common/cli.rs"]
mod cli;

use cli::{TempDir, lughac, text};

const MANIFEST: &str = "[package]\nname = \"spans\"\nversion = \"1.0.0\"\nsource = \"src\"\n";

const LIB: &str = "public extern struct Span { public start: c_size, public end: c_size }

extern fun span_len(s: Span): c_size { s.end - s.start }
";

const TARGETS: &str = "  targets aarch64-apple-darwin aarch64-linux-android aarch64-pc-windows-gnu aarch64-unknown-linux-gnu aarch64-unknown-linux-musl armv7-linux-androideabi armv7-unknown-linux-gnueabihf armv7-unknown-linux-musleabihf wasm32-unknown-unknown x86_64-linux-android x86_64-pc-windows-gnu x86_64-unknown-linux-gnu x86_64-unknown-linux-musl\n";

const THIRTY_TWO: &str = "armv7-linux-androideabi, armv7-unknown-linux-gnueabihf, armv7-unknown-linux-musleabihf, wasm32-unknown-unknown";

/// A package folder with `lib` as `src/lib.la`.
fn package(lib: &str) -> TempDir {
    let dir = TempDir::with(&[("lugha.toml", MANIFEST.as_bytes())]);
    std::fs::create_dir_all(dir.0.join("src")).expect("temp dir is writable");
    std::fs::write(dir.0.join("src/lib.la"), lib).expect("temp dir is writable");
    dir
}

/// The `abi c` section `lughac api` prints for `lib`, from its `abi c` line.
fn section(lib: &str) -> String {
    let dir = package(lib);
    let out = lughac(&dir.0, &["api"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let printed = text(&out.stdout);
    match printed.find("abi c\n") {
        Some(at) => printed[at..].to_string(),
        None => String::new(),
    }
}

/// `--check`'s exit code and output after `--write` with `LIB` and then
/// `lib.la` changed to `changed`.
fn check_after(changed: &str) -> (Option<i32>, String) {
    let dir = package(LIB);
    let wrote = lughac(&dir.0, &["api", "--write"]);
    assert_eq!(wrote.status.code(), Some(0), "{}", text(&wrote.stderr));
    std::fs::write(dir.0.join("src/lib.la"), changed).expect("temp dir is writable");
    let out = lughac(&dir.0, &["api", "--check"]);
    (out.status.code(), text(&out.stdout))
}

#[test]
fn each_layout_is_recorded_for_every_target() {
    let expected = format!(
        "abi c\n{TARGETS}  export size_t span_len(Span)
  struct Span {{ size_t start; size_t end; }}
  layout Span: 16 bytes, align 8; start at 0, end at 8
  layout Span on {THIRTY_TWO}: 8 bytes, align 4; start at 0, end at 4
"
    );
    assert_eq!(section(LIB), expected);
}

#[test]
fn exports_are_written_as_the_header_declares_them() {
    let lib = "extern type Db;
public extern struct Unused { public n: i32 }
extern fun digest(data: u8[]): u8[] { data }
extern fun tick() {}
extern fun save(fs: Fs, path: string): bool { fs.cwd().exists(path) }
extern fun open_ok(db: Db): bool { true }
";
    let got = section(lib);
    let lines: Vec<&str> = got.lines().skip(2).collect();
    assert_eq!(
        lines,
        [
            "  export LughaBytes digest(const uint8_t *, size_t)",
            "  export bool open_ok(Db *)",
            "  export bool save(const char *)",
            "  export void tick(void)",
            "  handle Db",
        ]
    );
}

#[test]
fn a_package_without_exports_has_no_section() {
    assert_eq!(section("public fun area(): i64 = 1;\n"), "");
}

#[test]
fn check_is_silent_after_write() {
    let dir = package(LIB);
    lughac(&dir.0, &["api", "--write"]);
    let out = lughac(&dir.0, &["api", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stdout));
}

#[test]
fn a_field_grown_on_some_targets_is_named_there() {
    let changed = LIB
        .replace("public end: c_size", "public end: u64")
        .replace("s.end - s.start", "s.end.truncate<i64>() - s.start");
    let (code, out) = check_after(&changed);
    assert_eq!(code, Some(1));
    let expected = format!(
        "lugha.api is out of date: the public API changed
  breaking  spans.Span's field `end: i64` is now `end: u64`: code that uses it may no longer compile
  breaking  C: struct Span's field `size_t end` is now `uint64_t end`: C built against the old header reads it wrongly
  breaking  C: Span grew from 8 to 16 bytes (align 4 to 8) on {THIRTY_TWO}: C built against the old header passes and reads it wrongly there
verdict: breaking; spans 1.0.0 needs version 2.0.0
run `lughac api --write` to accept the change
"
    );
    assert_eq!(out, expected);
}

#[test]
fn each_c_change_is_named() {
    let cases = [
        (
            "public extern struct Span { public start: c_size, public end: c_size }\n",
            "breaking  C: export span_len was removed",
        ),
        (
            &*LIB.replace("span_len(s: Span): c_size", "span_len(s: Span): i64"),
            "breaking  C: export span_len changed from `export size_t span_len(Span)` to `export int64_t span_len(Span)`",
        ),
        (
            &*LIB.replace(
                "public start: c_size, public end: c_size",
                "public end: c_size, public start: c_size",
            ),
            "breaking  C: struct Span's fields are in a new order",
        ),
        (
            &*format!("{LIB}extern fun zero(): i64 {{ 0 }}\n"),
            "minor     C: export zero was added",
        ),
    ];
    for (changed, line) in cases {
        let (code, out) = check_after(changed);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.contains(line), "{line}\nnot in\n{out}");
    }
}

#[test]
fn a_target_lughac_no_longer_knows_is_no_change() {
    let dir = package(LIB);
    lughac(&dir.0, &["api", "--write"]);
    let file = dir.0.join("lugha.api");
    let written = std::fs::read_to_string(&file).expect("written");
    let old = written.replace("  targets ", "  targets riscv64-unknown-linux-gnu ");
    std::fs::write(&file, old).expect("temp dir is writable");
    let out = lughac(&dir.0, &["api", "--check"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stdout),
        "lugha.api is out of date: its version or layout changed
verdict: none
run `lughac api --write` to accept the change
"
    );
}
