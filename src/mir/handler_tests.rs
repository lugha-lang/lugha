//! `independent(f)`: each failure goes to `f`, in the failing task; a
//! panic in `f` fails the scope. Checked against what compiled lughac
//! prints running the same program.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const HANDLED: &str = r#"
struct Oops { n: i64 }

impl Display for Oops { fun show(self): string = "oops {self.n}"; }

impl Error for Oops {}

fun bad(n: i64): Result<i64, string> = Err("bad {n}");

fun worse(n: i64): Result<i64, Oops> = Err(Oops { n: n });

fun boom(): i64 {
    panic("boom")
}

fun main(console: Console) {
    let (seen, failures) = Chan<string>.new(8);
    let r = scope s independent(fun(f: Failure) {
        let how = match f.kind {
            .Error(e) => "{e}",
            .Panic(_) => "panicked",
            _ => "other",
        };
        seen.send("{f.task}: {how}");
    }) {
        let t = s.spawn(bad(1));
        t.name("first");
        s.spawn(bad(2));
        s.spawn(boom());
        let ok = s.spawn(bad(3));
        console.println(ok.join().is_err());
        3
    };
    let typed = scope<Oops> s independent(fun(f: Failure<Oops>) {
        match f.kind {
            .Error(e) => seen.send("typed {e.n}"),
            _ => seen.send("other"),
        }
    }) {
        s.spawn(worse(4));
        "done"
    };
    let loud = scope s independent(fun(f: Failure) {
        panic("handler {f.task}");
    }) {
        s.spawn(boom());
        5
    };
    seen.close();
    let mut lines: string[] = [];
    while let .Some(l) = failures.recv() {
        lines.push(l);
    }
    console.println(lines.sort().debug());
    let failed = match loud {
        .Err(f) => f.task,
        .Ok(_) => "none",
    };
    console.println("{r.debug()} {typed.debug()} {failed}");
}
"#;

#[test]
fn each_failure_goes_to_the_handler_as_compiled() {
    let printed = "true\n[\"bad: bad 2\", \"bad: bad 3\", \"boom: panicked\", \"first: bad 1\", \"typed 4\"]\n\
                   Ok(3) Ok(\"done\") boom\n";
    assert_eq!(ran(HANDLED), (printed.into(), 0));
}

#[test]
fn the_handler_is_the_scopes_last_setting() {
    let printed = print(&bodies(HANDLED));
    assert!(
        printed.contains("rt.scope_enter<s independent(f)>("),
        "{printed}"
    );
    assert!(
        printed.contains("rt.scope_enter<s independent(f) typed>("),
        "{printed}"
    );
}
