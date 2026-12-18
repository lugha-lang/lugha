//! Channels and `select` compiled from the experimental MIR
//! (`--via=mir`), run with objects counted and freed ones poisoned, at
//! `-O0` and `-O2`: values sent, buffered, given back and released, and
//! the places a panic reports.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// Runs `file` (in `dir`) from the MIR at `-O0` and `-O2` with objects
/// counted and freed ones poisoned, on one worker as the suite runs:
/// what it printed, its stderr and code.
fn counted_run(dir: &Path, file: &str) -> Vec<(String, String, Option<i32>)> {
    ["-O0", "-O2"]
        .iter()
        .map(|level| {
            let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
                .args(["run", "--via=mir", level, file])
                .current_dir(dir)
                .env("LUGHA_WORKERS", "1")
                .env("LUGHA_RC_REPORT", "1")
                .env("LUGHA_RC_POISON", "1")
                .output()
                .expect("lughac starts");
            (text(&out.stdout), text(&out.stderr), out.status.code())
        })
        .collect()
}

#[test]
fn a_producer_a_for_loop_and_select_run_from_the_mir() {
    let dir = TempDir::with(&[("chan.la", "import std.task;\n\nfun produce(tx: Sender<i64>, n: i64) {\n    for i in 0..n {\n        tx.send(i * i);\n    }\n    tx.close();\n}\n\nfun main(console: Console) {\n    let r = scope s {\n        let (tx, rx) = Chan<i64>.new(2);\n        s.spawn(produce(tx, 5));\n        let mut sum = 0;\n        for x of rx {\n            sum += x;\n        }\n        sum\n    };\n    console.println(r.debug());\n    let (a, b) = Chan<string>.new(1);\n    select {\n        got = b.recv() => console.println(\"got {got.debug()}\"),\n        after(5) => console.println(\"nothing yet\"),\n    }\n    a.send(\"hi\");\n    select {\n        got = b.recv() => console.println(\"got {got.debug()}\"),\n        default => console.println(\"empty\"),\n    }\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "chan.la") {
        assert_eq!(out, "Ok(30)\nnothing yet\ngot Some(\"hi\")\n", "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn values_given_back_released_and_a_closed_send_panic_where_written() {
    let dir = TempDir::with(&[("jobs.la", "struct Job {\n    id: i64,\n    tags: string[],\n}\n\nfun main(console: Console) {\n    let (tx, rx) = Chan<Job>.new(1);\n    let (otx, orx) = Chan<string>.new(1);\n    tx.send(Job { id: 1, tags: [\"a\"] });\n    // The channel is full: the other arm wins, the job is released.\n    select {\n        tx.send(Job { id: 2, tags: [\"b\", \"c\"] }) => console.println(\"sent 2\"),\n        otx.send(\"note\") => console.println(\"sent note\"),\n    }\n    console.println(orx.try_recv().debug());\n    console.println(orx.try_recv().debug());\n    match tx.try_send(Job { id: 3, tags: [] }) {\n        .Sent => console.println(\"sent 3\"),\n        .Full(j) => console.println(\"full, kept {j.id}\"),\n        .Closed(j) => console.println(\"closed, kept {j.id}\"),\n    }\n    let got = rx.recv();\n    console.println(got.map(fun(j: Job): i64 { j.id }).debug());\n    tx.close();\n    match tx.try_send(Job { id: 4, tags: [\"d\"] }) { .Closed(j) => console.println(\"closed {j.tags.len}\"), _ => console.println(\"?\") }\n    console.println(rx.try_recv().debug());\n    console.println(rx.recv().is_none());\n    console.println(tx.is(tx));\n    let (rtx, rrx) = Ring<string>.new(2);\n    for w of [\"x\", \"y\", \"z\"] {\n        console.println(rtx.try_send(w).debug());\n    }\n    select {\n        v = rrx.recv() => console.println(\"ring {v.debug()}\"),\n        after(10) => console.println(\"timed out\"),\n    }\n    let (utx, urx) = Chan<i64[]>.unbounded();\n    for i in 0..4 {\n        utx.send([i, i]);\n    }\n    utx.close();\n    let mut total = 0;\n    for xs of urx {\n        total += xs[0] + xs[1];\n    }\n    console.println(total);\n    otx.close();\n    otx.send(\"late\");\n}\n".as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "jobs.la") {
        let want = "sent note\nReady(\"note\")\nEmpty\nfull, kept 3\nSome(1)\nclosed 1\nClosed\ntrue\ntrue\nSent\nSent\nFull(\"z\")\nring Some(\"x\")\n12\n";
        assert_eq!(out, want, "{err}");
        assert!(
            err.contains("panic: send on a closed channel at jobs.la:48:5"),
            "{err}"
        );
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(101));
    }
}
