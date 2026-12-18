//! Channels and `select`: making a channel, sending a held value,
//! receiving through the receiving end, a ring's own `try_send`, the case
//! table, comparing ends, and the places a panic or a wait reports.

use super::{function, gap, ir};

#[test]
fn a_new_channel_is_the_runtimes_with_its_receiving_end() {
    let ir = ir(
        "fun main(console: Console) { let (tx, rx) = Chan<i64>.new(2); tx.send(1); console.println(rx.recv().debug()); }",
    );
    let main = function(&ir, "main");
    for call in [
        "@lugha_rt_chan_new(i64 2, i64 8",
        "@lugha_rt_rc_chan_setup(",
        "@lugha_rt_chan_end(",
    ] {
        assert!(main.contains(call), "{call}: {main}");
    }
}

#[test]
fn a_sent_value_is_held_and_marked_before_it_goes() {
    let ir = ir(
        "fun main(console: Console) { let (tx, rx) = Chan<string[]>.new(1); let xs = [\"a\"]; tx.send(xs); console.println(xs.len); }",
    );
    let main = function(&ir, "main");
    let send = main.find("@lugha_rt_chan_send(").expect(main);
    let before = &main[..send];
    assert!(before.contains("@lugha_rt_rc_mark("), "{main}");
    assert!(before.contains("@lugha_rc_inc("), "{main}");
}

#[test]
fn a_rings_try_send_is_the_rings_own() {
    let ir = ir(
        "fun main(console: Console) { let (tx, rx) = Ring<i64>.new(1); console.println(tx.try_send(1).debug()); }",
    );
    let main = function(&ir, "main");
    assert!(main.contains("@lugha_rt_ring_new("), "{main}");
    assert!(main.contains("@lugha_rt_ring_try_send("), "{main}");
    assert!(!main.contains("@lugha_rt_chan_try_send("), "{main}");
}

#[test]
fn a_receive_loads_the_channel_from_the_receiving_end() {
    let ir = ir(
        "fun main(console: Console) { let (tx, rx) = Chan<i64>.new(1); tx.close(); console.println(rx.recv().is_none()); }",
    );
    let main = function(&ir, "main");
    let recv = main.find("@lugha_rt_chan_recv(ptr %chan").expect(main);
    assert!(main[..recv].contains("%chan = load ptr"), "{main}");
}

#[test]
fn select_fills_a_case_table_and_an_arm_reads_its_case() {
    let ir = ir(
        "fun main(console: Console) { let (tx, rx) = Chan<i64>.new(1); select { v = rx.recv() => console.println(v.debug()), default => console.println(0), } }",
    );
    let main = function(&ir, "main");
    assert!(
        main.contains("@lugha_rt_task_select(ptr %cases, i64 1, i64 -1, i32 1"),
        "{main}"
    );
    assert!(main.contains("%select.cases = alloca ptr"), "{main}");
    assert!(main.contains("%case.ok"), "{main}");
}

#[test]
fn a_panic_and_a_wait_report_where_they_were_written() {
    let ir = ir(
        "fun main(console: Console) {\n    let (tx, rx) = Chan<i64>.new(1);\n    tx.close();\n    tx.send(1);\n}\n",
    );
    let main = function(&ir, "main");
    // `tx.send(1)` on line 4, column 5.
    assert!(
        main.contains("@lugha_rt_chan_send(") && main.contains("i64 4, i64 5)"),
        "{main}"
    );
}

#[test]
fn comparing_two_ends_compares_pointers() {
    let ir = ir(
        "fun main(console: Console) { let (tx, rx) = Chan<i64>.new(1); console.println(rx.is(rx)); }",
    );
    assert!(function(&ir, "main").contains("icmp eq ptr"), "{ir}");
}

#[test]
fn an_actor_is_still_not_compiled() {
    let src = "actor Counter { n: i64 }\nimpl Counter { fun get(self): i64 = self.n; }\nfun main(console: Console) { let r = scope s { let c = s.spawn(Counter { n: 1 }); c.get() }; console.println(r.is_ok()); }";
    assert_eq!(gap(src), "a value of type actor");
}
