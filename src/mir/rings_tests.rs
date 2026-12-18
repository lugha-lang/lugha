//! Rings: a channel of fixed places whose writing end only tries to
//! send, each program checked against what compiled lughac prints.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const BASICS: &str = r#"
// A ring: `try_send` until full (the value comes back), receiving in
// order, closing: what is left, then `None`.
fun main(console: Console) {
    let (tx, rx) = Ring<i64>.new(3);
    for i in 0..5 {
        match tx.try_send(i) {
            .Sent => console.println("sent {i}"),
            .Full(v) => console.println("full {v}"),
            .Closed(v) => console.println("closed {v}"),
        }
    }
    console.println(rx.recv().debug());
    console.println(rx.try_recv().debug());
    tx.close();
    match tx.try_send(9) { .Closed(v) => console.println("closed {v}"), _ => {} }
    for x of rx { console.println("left {x}"); }
    console.println(rx.recv().debug());
}
"#;

const UNREAD: &str = r#"
// A ring whose receiver is gone: what it buffered is let go of, its own
// writing end included, and `try_send` gives the value back as `.Closed`.
struct Back {
    tx: RingSender<Back>,
}

fun unread(): RingSender<string> {
    let (tx, rx) = Ring<string>.new(2);
    tx.try_send("kept");
    tx
}

fun main(console: Console) {
    let tx = unread();
    console.println(tx.try_send("late").debug());
    for i in 0..50 {
        let (btx, brx) = Ring<Back>.new(1);
        btx.try_send(Back { tx: btx });
    }
    console.println("done");
}
"#;

#[test]
fn a_ring_fills_gives_values_back_and_closes_as_compiled() {
    let printed =
        "sent 0\nsent 1\nsent 2\nfull 3\nfull 4\nSome(0)\nReady(1)\nclosed 9\nleft 2\nNone\n";
    assert_eq!(ran(BASICS), (printed.into(), 0));
    let printed = print(&bodies(BASICS));
    assert!(printed.contains("rt.ring_new(const 3)"), "{printed}");
    // A ring's writing end tries through the ring's own call.
    assert!(printed.contains("rt.ring_try_send("), "{printed}");
}

#[test]
fn a_select_arm_names_the_case_it_received_on() {
    let src = "fun main(console: Console) {\n\
        let (a, ra) = Chan<i64>.new(1);\n\
        let (b, rb) = Chan<i64>.new(1);\n\
        b.send(2);\n\
        select {\n\
            x = ra.recv() => console.println(x.debug()),\n\
            y = rb.recv() => console.println(y.debug()),\n\
        }\n\
    }\n";
    assert_eq!(ran(src), ("Some(2)\n".into(), 0));
    let printed = print(&bodies(src));
    for pin in ["rt.received<0>()", "rt.received<1>()", "rt.try_send"] {
        assert_eq!(
            printed.contains(pin),
            pin != "rt.try_send",
            "{pin}: {printed}"
        );
    }
}

#[test]
fn an_unread_ring_lets_go_of_what_it_holds_its_own_end_included() {
    assert_eq!(ran(UNREAD), ("Closed(\"late\")\ndone\n".into(), 0));
}

#[test]
fn a_ring_of_no_places_panics() {
    let src = "fun main() {\n    let (tx, rx) = Ring<i64>.new(0);\n}\n";
    assert_eq!(ran(src), (String::new(), 101));
}
