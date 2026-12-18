//! Scopes and tasks: the record, spawning, joining, catching a body's
//! panic, preemption points, and what isn't compiled yet.

use super::{function, gap, ir};

/// The work a task does; these tests load no `std` modules.
const SLEEPER: &str = "fun work(n: i64): i64 = n * 2;\n";

#[test]
fn a_scopes_record_is_a_slot_of_the_frame_the_runtime_fills() {
    let ir = ir(&format!(
        "{SLEEPER}fun main(console: Console) {{ let r = scope s {{ s.spawn(work(1)).join().unwrap_or(0) }}; console.println(r.is_ok()); }}"
    ));
    let main = function(&ir, "main");
    assert!(main.contains("%scope.record = alloca [26 x i64]"), "{main}");
    for call in [
        "@lugha_rt_scope_enter(ptr %scope.record",
        "@lugha_rt_scope_end(",
        "@lugha_rt_scope_exit(",
    ] {
        assert!(main.contains(call), "{call}: {main}");
    }
}

#[test]
fn spawn_starts_codegens_task_entry_and_join_waits_for_its_status() {
    let ir = ir(&format!(
        "{SLEEPER}fun main(console: Console) {{ let r = scope s {{ s.spawn(work(1)).join().unwrap_or(0) }}; console.println(r.is_ok()); }}"
    ));
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_task_spawn_in("), "{main}");
    assert!(main.contains("@lugha_task_main.0"), "{main}");
    assert!(main.contains("@lugha_rt_task_join_status("), "{main}");
    // A task's failure is reported through the prelude's own function.
    assert!(
        ir.contains("@\"lugha_fn_$prelude/$report_failure\""),
        "{ir}"
    );
}

#[test]
fn a_panic_in_the_body_is_caught_by_the_scope_and_goes_on() {
    let ir = ir(&format!(
        "{SLEEPER}fun main(console: Console) {{ let n = [1]; let r = scope s {{ s.spawn(work(1)); if n.len > 0 {{ panic(\"no\"); }} 1 }}; console.println(r.is_err()); }}"
    ));
    let main = function(&ir, "main");
    let caught = main.find("@lugha_rt_scope_caught(").expect(main);
    // The catch goes on to the scope's end, not back to unwinding.
    let after = &main[caught..];
    let line_end = after.find("\n\n").unwrap_or(after.len());
    assert!(!after[..line_end].contains("_Unwind_Resume"), "{main}");
    assert!(after.contains("@lugha_rt_scope_exit("), "{main}");
}

#[test]
fn a_program_that_spawns_counts_down_to_preemption() {
    let ir = ir(&format!(
        "{SLEEPER}fun main(console: Console) {{ let r = scope s {{ s.spawn(work(1)).join().unwrap_or(0) }}; console.println(r.is_ok()); }}"
    ));
    assert!(
        function(&ir, "work").contains("@lugha_rt_task_preempt("),
        "{ir}"
    );
}

#[test]
fn main_taking_a_scope_gets_the_root_one() {
    let ir = ir(&format!(
        "{SLEEPER}fun main(console: Console, root: Scope) {{ console.println(root.spawn(work(1)).join().unwrap_or(0)); }}"
    ));
    let start = ir.find("define internal i32 @lugha_entry(").expect(&ir);
    let entry = &ir[start..start + ir[start..].find("\n}").expect("its end")];
    assert!(entry.contains("@lugha_rt_scope_root("), "{entry}");
}

#[test]
fn shields_handlers_and_pinned_scopes_are_not_compiled_yet() {
    let shield = "fun main(console: Console) { let r = scope s { shield within 10 { console.println(1); } 1 }; console.println(r.is_ok()); }";
    assert_eq!(gap(shield), "shields");
    let pinned =
        "fun main(console: Console) { let r = scope s pinned { 1 }; console.println(r.is_ok()); }";
    assert_eq!(gap(pinned), "a `pinned` scope");
    let handler = "fun main(console: Console) { let r = scope s independent(fun(f: Failure) { }) { 1 }; console.println(r.is_ok()); }";
    assert_eq!(gap(handler), "an `independent(f)` scope's handler");
}
