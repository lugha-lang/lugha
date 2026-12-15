//! The experimental MIR against the compiler: every `tests/programs/` case
//! that lowers fully is interpreted, and must print what the compiled
//! program prints and exit the same way. Cases the MIR can't lower yet
//! are counted, never failed.

// Only the runner's discovery is used here: running processes isn't.
#[allow(dead_code, unused_imports)]
mod support;

#[path = "common/cli.rs"]
mod cli;

use std::collections::BTreeMap;
use std::path::Path;

use lugha::driver::{Interpreted, interpret};
use support::runner::{Mode, discover, format_malformed};

#[test]
fn lowered_programs_match_the_compiled_ones() {
    let workdir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases = match discover(&workdir.join("tests/programs")) {
        Ok(cases) => cases,
        Err(malformed) => panic!("\n{}", format_malformed(&malformed)),
    };
    let (mut lowered, mut matched, mut too_long) = (0, 0, 0);
    let mut failures = Vec::new();
    let mut gaps: BTreeMap<String, usize> = BTreeMap::new();
    let mut considered = 0;
    for case in &cases {
        let Mode::Run { stdout, exit, .. } = &case.mode else {
            continue;
        };
        // The interpreter gives a program no arguments, input or environment.
        let extras = &case.extras;
        if !extras.args.is_empty() || extras.stdin.is_some() || !extras.envvars.is_empty() {
            continue;
        }
        considered += 1;
        match interpret(&case.path) {
            Interpreted::Ran { stdout: out, code } => {
                lowered += 1;
                if out == *stdout && code == *exit {
                    matched += 1;
                } else {
                    failures.push(format!(
                        "{}: printed {:?} and exited {code}; the compiled program prints {:?} and exits {exit}",
                        case.name,
                        String::from_utf8_lossy(&out),
                        String::from_utf8_lossy(stdout),
                    ));
                }
            }
            Interpreted::TooLong => too_long += 1,
            Interpreted::Unsupported(what) => *gaps.entry(what).or_default() += 1,
            Interpreted::Rejected => {}
            Interpreted::Broken(why) => failures.push(format!("{}: broken MIR: {why}", case.name)),
        }
    }
    let mut common: Vec<_> = gaps.into_iter().collect();
    common.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    eprintln!(
        "mir: {lowered} of {considered} programs lower; {matched} of {lowered} match; {too_long} too long to interpret"
    );
    for (what, count) in common.iter().take(10) {
        eprintln!("  {count:4}  {what}");
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    assert!(lowered > 0, "no program lowered");
}

/// Tasks, a channel, a failing scope, `select` and a deadlock, with
/// `std.task`'s sleep and yield: as compiled lughac runs it on one worker.
const TASKS: &str = r#"import std.task;

fun produce(tx: Sender<i64>, n: i64) {
    for i in 0..n {
        tx.send(i);
    }
    tx.close();
}

fun square(x: i64): i64 = x * x;

fun fail(): i64 {
    task.sleep(5);
    panic("boom");
}

fun main(console: Console) {
    let total = scope s {
        let (tx, rx) = Chan<i64>.new(1);
        s.spawn(produce(tx, 4));
        let t = s.spawn(square(7));
        let mut sum = 0;
        for x of rx {
            console.println("got {x}");
            sum += x;
        }
        sum + t.join().unwrap()
    };
    console.println(total.debug());
    let r = scope s {
        s.spawn(fail());
        task.sleep(100);
        console.println("never");
    };
    match r {
        .Ok(_) => console.println("ok"),
        .Err(f) => console.println("{f.task} failed"),
    }
    let (tx, rx) = Chan<string>.new(0);
    let picked = scope s {
        s.spawn(fun() { task.yield_now(); tx.send("late"); }());
        select {
            v = rx.recv() => v,
            after(50) => None,
        }
    };
    console.println(picked.debug());
    let (_, never) = Chan<i64>.new(0);
    console.println("waiting");
    never.recv();
}
"#;

#[test]
fn tasks_and_channels_run_as_on_one_worker() {
    let dir = cli::TempDir::with(&[("main.la", TASKS.as_bytes())]);
    let printed = "got 0\ngot 1\ngot 2\ngot 3\nOk(55)\nfail failed\nOk(Some(\"late\"))\nwaiting\n";
    assert_eq!(
        interpret(&dir.0.join("main.la")),
        Interpreted::Ran {
            stdout: printed.into(),
            code: 101
        }
    );
}
