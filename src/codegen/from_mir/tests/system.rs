//! The system's calls: `main`'s capabilities from the prelude's makers,
//! `$os` calls through codegen's out-slots, stdin read by the real
//! console's own method, and a resource counted and shown.

use super::ir;

/// The definition of the function whose symbol contains `name` in `ir`.
fn defined<'a>(ir: &'a str, name: &str) -> &'a str {
    let start = (ir.match_indices("\ndefine "))
        .map(|(i, _)| i + 1)
        .find(|&i| (ir[i..].lines().next()).is_some_and(|l| l.contains(name)))
        .unwrap_or_else(|| panic!("no `{name}` defined in {ir}"));
    let end = start + ir[start..].find("\n}").expect("its end");
    &ir[start..end]
}

const FILES: &str = "fun main(console: Console, fs: Fs) {\n\
        let d = fs.cwd();\n\
        console.println(d.exists(\"notes.txt\"));\n\
        console.println(d.read_file(\"notes.txt\").is_ok());\n\
    }\n";

#[test]
fn main_s_capability_is_its_maker_s() {
    let ir = ir(FILES);
    let main = defined(&ir, "@lugha_entry(");
    assert!(main.contains("@\"lugha_fn_$prelude/$fs\"("), "{main}");
    assert!(main.contains("@lugha_rt_lockdown(i64 1"), "{main}");
}

#[test]
fn a_system_call_fills_its_slots_or_just_returns() {
    let ir = ir(FILES);
    let cwd = defined(&ir, "$Fs/cwd");
    assert!(cwd.contains("call i32 @lugha_rt_dir_cwd(ptr %out"), "{cwd}");
    let exists = defined(&ir, "$Dir/exists");
    assert!(exists.contains("call i64 @lugha_rt_dir_kind("), "{exists}");
}

#[test]
fn a_line_is_read_by_the_real_console_s_method() {
    let lines = ir("fun main(console: Console) { console.println(console.read_line().debug()); }");
    let read = defined(&lines, "$Console/read_line");
    assert!(read.contains("call i32 @lugha_rt_read_line("), "{read}");
    let bytes = ir("fun main(console: Console) { console.println(console.read_bytes().is_ok()); }");
    assert!(
        bytes.contains("call i32 @lugha_rt_read_stdin_bytes("),
        "{bytes}"
    );
}

#[test]
fn a_resource_is_counted_and_shows_only_what_it_is() {
    let ir = ir("fun main(console: Console, fs: Fs) { console.println(fs.cwd().debug()); }");
    assert!(ir.contains("c\"<$Resource>"), "{ir}");
    let read_only = defined(&ir, "$Dir/read_only");
    assert!(
        read_only.contains("@lugha_rc_inc(ptr %held)"),
        "{read_only}"
    );
}
