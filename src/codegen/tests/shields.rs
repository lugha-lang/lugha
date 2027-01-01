//! Shields through the runtime's own calls, an `independent(f)` scope's
//! handler, `pinned` scopes, and the debug forms of tasks and channels.

use super::{function, ir};

#[test]
fn a_shield_enters_holds_an_unwind_and_ends() {
    let ir = ir(
        "fun main(console: Console) { shield within 10 { console.println(1); } console.println(2); }",
    );
    let main = function(&ir, "main");
    for call in [
        "@lugha_rt_shield_enter(i64 10)",
        "@lugha_rt_shield_exit()",
        "@lugha_rt_shield_caught()",
        "@lugha_rt_shield_end()",
    ] {
        assert!(main.contains(call), "{call} in {main}");
    }
    assert!(!main.contains("@lugha_rt_shield_lost("), "{main}");
}

#[test]
fn a_shield_with_a_value_checks_it_was_not_cut_off() {
    let ir = ir("fun main(): i32 { let n: i32 = shield within 10 { 3 }; n }");
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_shield_lost()"), "{main}");
}

#[test]
fn a_handler_and_pinning_are_the_scopes_settings() {
    let handler = ir(
        "fun main(console: Console) { let r = scope s independent(fun(f: Failure) { console.println(\"{f}\"); }) { 1 }; console.println(r.is_ok()); }",
    );
    let main = function(&handler, "main");
    let enter = (main.lines())
        .find(|l| l.contains("@lugha_rt_scope_enter("))
        .expect(main);
    assert!(enter.contains("i32 2, ptr %f"), "{enter}");
    assert!(enter.contains("ptr @lugha_scope_panic"), "{enter}");
    let pinned = ir(
        "fun main(console: Console) { let r = scope s pinned { 1 }; console.println(r.is_ok()); }",
    );
    let main = function(&pinned, "main");
    let enter = (main.lines())
        .find(|l| l.contains("@lugha_rt_scope_enter("))
        .expect(main);
    assert!(enter.contains("i32 1, ptr null)"), "{enter}");
}

#[test]
fn a_tasks_and_a_channels_debug_forms_are_constants() {
    let ir = ir(
        "fun one(): i64 = 1;\nfun main(root: Scope, console: Console) { let t = root.spawn(one()); let (tx, rx) = Chan<i64>.new(1); console.println(t.debug()); console.println(rx.debug()); tx.close(); }",
    );
    assert!(ir.contains("c\"<task>"), "{ir}");
    assert!(ir.contains("c\"<chan>"), "{ir}");
}
