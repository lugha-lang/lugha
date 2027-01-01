//! Scopes, tasks and channels, each program checked against what compiled
//! lughac prints running it on one worker (`LUGHA_WORKERS=1`).

use crate::mir::print;
use crate::mir::test_util::{bodies, counting_calls, ran};

const HANDLES: &str = r#"fun square(x: i64): i64 = x * x;

fun wait_on(console: Console, rx: Receiver<i64>): i64 {
    defer console.println("wait_on let go");
    match rx.recv() {
        .Some(v) => v,
        .None => -1,
    }
}

fun bad(n: i64): Result<i64, string> {
    if n > 1 {
        return Err("too big: {n}");
    }
    Ok(n)
}

fun boom(): i64 {
    panic("boom");
}

fun early(console: Console, rx: Receiver<i64>): i64 {
    let r = scope s {
        let t = s.spawn(wait_on(console, rx));
        if true {
            return 7;
        }
        t.join().unwrap()
    };
    console.println("unreachable {r.is_ok()}");
    0
}

fun main(console: Console) {
    let (tx, rx) = Chan<i64>.new(0);
    let r = scope s {
        let t = s.spawn(square(6));
        let a = t.join().unwrap();
        let b = t.join().unwrap();
        let w = s.spawn(wait_on(console, rx));
        w.name("waiter");
        w.cancel("not needed");
        match w.join() {
            .Ok(v) => console.println("joined {v}"),
            .Err(.Cancelled(.Requested(why))) => console.println("cancelled: {why}"),
            .Err(_) => console.println("other"),
        }
        a + b
    };
    match r {
        .Ok(n) => console.println("sum {n}"),
        .Err(f) => console.println("failed in {f.task}"),
    }
    let r = scope s {
        s.spawn(bad(1));
        s.spawn(bad(5));
        console.println("body done");
    };
    match r {
        .Ok(_) => console.println("ok"),
        .Err(f) => console.println("{f.task} failed"),
    }
    let r = scope s independent {
        let t = s.spawn(boom());
        let u = s.spawn(square(3));
        match t.join() {
            .Err(.Panicked(_)) => console.println("panicked"),
            _ => console.println("other"),
        }
        u.join().unwrap()
    };
    match r {
        .Ok(n) => console.println("independent went on: {n}"),
        .Err(_) => console.println("failed"),
    }
    console.println(early(console, rx));
    tx.close();
}
"#;

const CHANNELS: &str = r#"fun take(console: Console, name: string, rx: Receiver<string>) {
    for v of rx {
        console.println("{name} got {v}");
    }
    console.println("{name} done");
}

fun give(console: Console, tx: Sender<string>, n: i64) {
    for i in 0..n {
        tx.send("v{i}");
        console.println("sent v{i}");
    }
}

fun main(console: Console) {
    let (tx, rx) = Chan<string>.new(0);
    let r = scope s {
        s.spawn(take(console, "a", rx));
        s.spawn(take(console, "b", rx));
        give(console, tx, 3);
        tx.close();
    };
    console.println(r.is_ok());
    let (tx, rx) = Chan<string>.new(2);
    let r = scope s {
        s.spawn(give(console, tx, 4));
        console.println("first {rx.recv().debug()}");
        tx.close();
    };
    console.println(r.is_ok());
    let (kept, kr) = Chan<string>.unbounded();
    for i in 0..3 {
        kept.send("k" + to_string(i));
    }
    kept.close();
    console.println("{kr.recv().debug()} {kr.recv().debug()} {kr.recv().debug()} {kr.recv().debug()}");
    let (held, _) = Chan<string>.new(1);
    held.send("dropped" + "");
    console.println(held.try_send("kept" + "").debug());
    let (a, ar) = Chan<i64>.new(1);
    let (b, br) = Chan<i64>.new(1);
    select {
        v = ar.recv() => console.println("a {v.debug()}"),
        default => console.println("nothing ready"),
    }
    b.send(2);
    select {
        v = ar.recv() => console.println("a {v.debug()}"),
        v = br.recv() => console.println("b {v.debug()}"),
    }
    select {
        a.send(9) => console.println("sent to a"),
        after(10) => console.println("timed out"),
    }
    select {
        a.send(10) => console.println("sent again"),
        after(10) => console.println("timed out"),
    }
    let (buffered, _br) = Chan<string>.new(4);
    buffered.send("left" + " behind");
    let (closed, _cr) = Chan<i64>.new(1);
    closed.close();
    closed.send(1);
}
"#;

const PREEMPTED: &str = r#"fun busy(console: Console, tx: Sender<i64>) {
    let mut n = 0;
    for i in 0..10000 {
        n += i % 7;
        if i % 2500 == 0 {
            tx.try_send(i);
        }
    }
    console.println("busy done {n}");
}

fun watch(console: Console, rx: Receiver<i64>) {
    for _ in 0..3 {
        match rx.try_recv() {
            .Ready(v) => console.println("saw {v}"),
            _ => console.println("saw nothing"),
        }
        let mut k = 0;
        while k < 3000 {
            k += 1;
        }
    }
}

fun cancelled(console: Console) {
    defer console.println("cancelled defer ran");
    let mut k = 0;
    loop {
        k += 1;
    }
}

fun main(console: Console) {
    let (tx, rx) = Chan<i64>.new(8);
    let r = scope s {
        s.spawn(busy(console, tx));
        s.spawn(watch(console, rx));
    };
    console.println(r.is_ok());
    let r = scope s {
        let t = s.spawn(cancelled(console));
        t.cancel("enough");
        t.join().is_err()
    };
    console.println(r.debug());
}
"#;

const NESTED: &str = r#"fun inner(console: Console, rx: Receiver<i64>): i64 {
    let r = scope t {
        t.spawn(sleeper(console, "inner task", rx));
        defer console.println("inner body defer");
        rx.recv();
        1
    };
    console.println("never after inner {r.is_ok()}");
    2
}

fun sleeper(console: Console, name: string, rx: Receiver<i64>): i64 {
    defer console.println("{name} unwound");
    match rx.recv() {
        .Some(v) => v,
        .None => 0,
    }
}

fun fails(): i64 {
    panic("outer fails");
}

fun parse(n: i64): Result<i64, string> {
    if n < 0 {
        return Err("negative");
    }
    Ok(n)
}

fun leave(console: Console, rx: Receiver<i64>): Result<i64, string> {
    let r = scope s {
        s.spawn(sleeper(console, "left behind", rx));
        let n = parse(-1)?;
        n
    };
    console.println("not here {r.is_ok()}");
    Ok(0)
}

fun late(console: Console): i64 {
    console.println("root task runs after main");
    3
}

fun main(console: Console, root: Scope) {
    let (tx, rx) = Chan<i64>.new(0);
    let r = scope s {
        s.spawn(inner(console, rx));
        s.spawn(fails());
    };
    match r {
        .Ok(_) => console.println("ok"),
        .Err(f) => console.println("{f.task} failed"),
    }
    console.println(leave(console, rx).debug());
    root.spawn(late(console));
    console.println("main ends");
    tx.close();
}
"#;

const DEADLOCK: &str = r#"fun main(console: Console) {
    let (tx, rx) = Chan<i64>.new(0);
    let r = scope s {
        s.spawn(fun() { tx.send(1); tx.send(2); }());
        console.println(rx.recv().debug());
    };
    console.println(r.is_ok());
}
"#;

#[test]
fn task_handles_join_cancel_name_and_fail_their_scopes() {
    let printed = "wait_on let go\ncancelled: not needed\nsum 72\nbody done\nbad failed\npanicked\nindependent went on: 9\nwait_on let go\n7\n";
    assert_eq!(ran(HANDLES), (printed.into(), 0));
}

#[test]
fn channels_hand_over_buffer_close_and_select_as_the_runtime_does() {
    // Nothing is left live, a string still buffered at the end included:
    // `ran` fails a run that ends holding objects.
    let printed = "a got v0\nsent v0\nsent v1\nsent v2\na got v1\na done\nb got v2\nb done\ntrue\n\
                   sent v0\nsent v1\nsent v2\nfirst Some(\"v0\")\nfalse\n\
                   Some(\"k0\") Some(\"k1\") Some(\"k2\") None\nClosed(\"kept\")\n\
                   nothing ready\nb Some(2)\nsent to a\ntimed out\n";
    assert_eq!(ran(CHANNELS), (printed.into(), 101));
}

#[test]
fn a_busy_task_gives_way_once_its_turn_is_spent() {
    let printed =
        "saw 0\nsaw 2500\nsaw 5000\nbusy done 29994\ntrue\ncancelled defer ran\nOk(true)\n";
    assert_eq!(ran(PREEMPTED), (printed.into(), 0));
}

#[test]
fn cancelling_unwinds_through_scopes_and_the_root_scope_outlives_main() {
    let printed = "inner task unwound\ninner body defer\nfails failed\nleft behind unwound\n\
                   Err(\"negative\")\nmain ends\nroot task runs after main\n";
    assert_eq!(ran(NESTED), (printed.into(), 0));
}

#[test]
fn every_task_waiting_is_a_deadlock() {
    assert_eq!(ran(DEADLOCK), ("Some(1)\n".into(), 101));
}

#[test]
fn runtime_calls_ticks_and_catches_print_by_name() {
    let src = "fun square(x: i64): i64 = x * x;\n\
               fun main(console: Console) {\n\
               let (tx, rx) = Chan<i64>.new(1);\n\
               let r = scope s { let t = s.spawn(square(3)); tx.send(t.join().unwrap()); rx.recv() };\n\
               console.println(r.is_ok());\n}\n";
    let printed = print(&bodies(src));
    for pin in [
        "fun main(_1: $prelude.Console)",
        "= call rt.chan_new(const 1) -> bb",
        "= call rt.scope_enter<s>() -> bb",
        "= call rt.spawn<square>(_",
        "= call rt.join(_",
        "= call rt.send(_",
        "= call rt.recv(_",
        "= call rt.scope_end(_",
        "= call rt.scope_exit(_",
        "catch _",
        "tick -> bb",
        "fun main.0(_1: env main.0): i64",
    ] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
}

#[test]
fn a_task_returning_ok_joins_to_that_ok_not_one_wrapped_in_another() {
    let src = "fun one(n: i64): Result<i64, string> = if n > 1 { Err(\"big\") } else { Ok(n) };\n\
               fun main(console: Console) {\n\
               let r = scope s {\n\
               let a = s.spawn(one(1)).join();\n\
               console.println(a.debug());\n\
               a.unwrap() + 1\n\
               };\n\
               console.println(r.debug());\n}\n";
    assert_eq!(ran(src), ("Ok(1)\nOk(2)\n".into(), 0));
}

#[test]
fn a_task_err_fails_the_scope_with_the_error_boxed() {
    let src = "struct Oops { code: i64 }\n\
               impl Display for Oops { fun show(self): string = \"oops {self.code}\"; }\n\
               impl Error for Oops {}\n\
               fun check(n: i64): Result<i64, Oops> = if n > 2 { Err(Oops { code: n }) } else { Ok(n) };\n\
               fun main(console: Console) {\n\
               let bad = scope s { s.spawn(check(5)); };\n\
               match bad { .Ok(_) => console.println(\"?\"), .Err(f) => console.println(\"failed: {f}\") }\n}\n";
    assert_eq!(
        ran(src),
        ("failed: task `check` failed: oops 5\n".into(), 0)
    );
}

#[test]
fn a_typed_scope_fails_with_the_error_itself() {
    let src = "enum SyncError { Net(string), Disk(i64) }\n\
               impl Display for SyncError { fun show(self): string = \"sync\"; }\n\
               impl Error for SyncError {}\n\
               fun download(): Result<i64, SyncError> = Err(SyncError.Net(\"timeout\"));\n\
               fun main(console: Console) {\n\
               let r: Result<(), Failure<SyncError>> = scope<SyncError> s { s.spawn(download()); };\n\
               match r { .Ok(_) => console.println(\"?\"), .Err(f) => match f.kind {\n\
               .Error(.Net(m)) => console.println(\"{f.task}: net {m}\"),\n\
               .Error(.Disk(c)) => console.println(\"disk {c}\"),\n\
               .Panic(m) => console.println(m),\n\
               .Deadline => console.println(\"deadline\"),\n\
               } }\n}\n";
    assert_eq!(ran(src), ("download: net timeout\n".into(), 0));
}

#[test]
fn loops_tick_where_the_cycle_collector_may_have_boxes_to_look_at() {
    let looped = |kept: &str| {
        let src = format!(
            "struct Node {{ next: Option<Ref<Node>> }}\n\
             fun main(console: Console) {{\n\
             let mut i = 0;\n\
             while i < 3 {{ let n = Ref.new({kept}); i += 1; }}\n\
             console.println(i);\n}}\n"
        );
        print(&bodies(&src)).contains("tick -> bb")
    };
    assert!(looped("Node { next: None }"));
    assert!(!looped("i"));
}

#[test]
fn every_entry_and_loop_ticks_when_call_costs_are_simulated() {
    // No tasks and no boxes: only the simulation counts down.
    let src = "fun fib(n: i64): i64 = if n < 2 { n } else { fib(n - 1) + fib(n - 2) };\n\
               fun main(console: Console) {\n\
               let mut i = 0;\n\
               while i < 3 { i += 1; }\n\
               console.println(fib(i));\n}\n";
    assert!(!print(&bodies(src)).contains("tick -> bb"));
    let printed = print(&counting_calls(src));
    let fib = &printed[printed.find("fun fib(").expect("fib lowered")..];
    // Printed bodies are separated by a blank line.
    let fib = &fib[..fib.find("\n\n").unwrap_or(fib.len())];
    assert!(fib.contains("tick -> bb"), "{fib}");
    let main = &printed[printed.find("fun main(").expect("main lowered")..];
    let main = &main[..main.find("\n\n").unwrap_or(main.len())];
    assert!(
        main.matches("tick -> bb").count() >= 2,
        "entry and loop: {main}"
    );
}
