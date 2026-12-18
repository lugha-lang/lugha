//! Actors: a state handed over in a counted block or built by a closure
//! on the actor's own task, the loop started as a task of the scope,
//! messages through handlers that call the method's body, `stop` with its
//! place, and the debug form of a handle.

use super::{function, gap, ir};

const TALLY: &str = "actor Tally {
    n: i64,
    fun add(mut self, k: i64) { self.n += k; }
    fun get(self): i64 = self.n;
}
";

/// The definition of `name` (a whole symbol, without `@`) in `ir`.
fn defined<'a>(ir: &'a str, name: &str) -> &'a str {
    let (head, quoted) = (format!("@{name}("), format!("@\"{name}\"("));
    let start = (ir.match_indices("\ndefine "))
        .map(|(i, _)| i + 1)
        .find(|&i| {
            (ir[i..].lines().next()).is_some_and(|l| l.contains(&head) || l.contains(&quoted))
        })
        .unwrap_or_else(|| panic!("no `{name}` defined in {ir}"));
    let end = start + ir[start..].find("\n}").expect("its end");
    &ir[start..end]
}

#[test]
fn a_state_goes_to_the_actor_in_a_block_and_its_loop_is_a_task() {
    let ir = ir(&format!(
        "{TALLY}fun main(root: Scope) {{ let t = root.spawn(Tally {{ n: 0 }}); }}"
    ));
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_actor_new(ptr %state"), "{main}");
    let started = main.find("@lugha_rt_actor_started(").expect(main);
    let spawn = main[..started]
        .rfind("@lugha_rt_task_spawn_in(")
        .expect(main);
    let spawn = main[spawn..].lines().next().expect(main);
    assert!(spawn.contains("@lugha_rt_actor_run"), "{spawn}");
}

#[test]
fn a_built_state_goes_to_the_actor_as_its_closure() {
    let ir = ir(
        "actor Tally { n: i64, fun new(n: i64): Self = Self { n: n }; }\nfun main(root: Scope) { let t = root.spawn(Tally.new(1)); }",
    );
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_actor_new(ptr null"), "{main}");
    assert!(main.contains("@lugha_rt_actor_build("), "{main}");
    let start = defined(&ir, "lugha_actor_Tally.$start");
    assert!(start.contains("@lugha_rt_actor_built("), "{start}");
}

#[test]
fn a_message_with_a_result_waits_and_one_without_does_not() {
    let ir = ir(&format!(
        "{TALLY}fun main(root: Scope): i32 {{ let t = root.spawn(Tally {{ n: 0 }}); t.add(2); let n = t.get(); 0 }}"
    ));
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_actor_cast("), "{main}");
    assert!(main.contains("@lugha_rt_actor_call("), "{main}");
    let add = defined(&ir, "lugha_actor_Tally.Tally/add");
    assert!(
        add.contains("call void @\"lugha_fn_Tally/add\"(ptr %0, i64"),
        "{add}"
    );
    let get = defined(&ir, "lugha_actor_Tally.Tally/get");
    assert!(
        get.contains("call i64 @\"lugha_fn_Tally/get\"(ptr %0)"),
        "{get}"
    );
}

#[test]
fn a_messages_arguments_are_held_and_marked_before_they_go() {
    let ir = ir(
        "actor Log { lines: string[], fun put(mut self, xs: string[]) { self.lines = xs; } }
fun main(root: Scope) { let l = root.spawn(Log { lines: [] }); let xs = [\"a\"]; l.put(xs); }",
    );
    let main = function(&ir, "main");
    let cast = main.find("@lugha_rt_actor_cast(").expect(main);
    assert!(main[..cast].contains("@lugha_rc_inc("), "{main}");
    assert!(main[..cast].contains("@lugha_rt_rc_mark("), "{main}");
}

#[test]
fn stop_names_its_place() {
    let ir = ir(&format!(
        "{TALLY}fun main(root: Scope) {{\n    let t = root.spawn(Tally {{ n: 0 }});\n    t.stop();\n}}"
    ));
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_actor_stop(ptr"), "{main}");
    assert!(main.contains("i64 8, i64 5)"), "{main}");
}

#[test]
fn instances_of_a_generic_actor_have_handlers_of_their_own() {
    let ir = ir(
        "actor Holder<T: Sendable> { v: T, fun get(self): T = self.v; }
fun main(root: Scope) { let a = root.spawn(Holder { v: 1 }); let b = root.spawn(Holder { v: \"x\" }); let x = a.get(); let y = b.get(); }",
    );
    assert!(ir.contains("@\"lugha_actor_Holder<i64>."), "{ir}");
    assert!(ir.contains("@\"lugha_actor_Holder<string>."), "{ir}");
}

#[test]
fn a_handle_is_compared_and_shown_without_its_address() {
    let ir = ir(&format!(
        "{TALLY}fun main(root: Scope, console: Console) {{ let t = root.spawn(Tally {{ n: 0 }}); console.println(t.is(t)); console.println(t.debug()); }}"
    ));
    let main = function(&ir, "main");
    assert!(main.contains("icmp eq ptr"), "{main}");
    assert!(ir.contains("<actor Tally>"), "{ir}");
}

#[test]
fn a_tasks_debug_form_is_still_a_gap() {
    let what = gap(
        "fun one(): i64 = 1;\nfun main(root: Scope, console: Console) { let t = root.spawn(one()); console.println(t.debug()); }",
    );
    assert_eq!(what, "the debug form of a value of type task");
}

#[test]
fn an_actor_gets_the_mailbox_it_was_declared_with() {
    let ir = ir(
        "actor Slow mailbox 3 { n: i64, fun get(self): i64 = self.n; }\nfun main(root: Scope) { let s = root.spawn(Slow { n: 0 }); }",
    );
    let main = function(&ir, "main");
    let new = &main[main.find("@lugha_rt_actor_new(").expect(main)..];
    assert!(new.lines().next().unwrap().ends_with("i64 3)"), "{main}");
}
