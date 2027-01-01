//! Iterators and the runtime's string methods, each program checked
//! against what compiled lughac prints.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const OBJECTIVE: &str = r#"struct Countdown { n: i64 }

impl Iter<i64> for Countdown {
    fun next(mut self): Option<i64> {
        if self.n == 0 {
            return None;
        }
        self.n -= 1;
        Some(self.n + 1)
    }
}

fun even(n: i64): bool = n % 2 == 0;

fun total(it: Iter<i64>): i64 {
    let mut sum = 0;
    for n of it {
        sum += n;
    }
    sum
}

fun main(console: Console) {
    let line = "  alpha,beta,,gamma  ";
    let parts = line.trim().split(",");
    console.println(parts.debug());
    console.println(parts.join(" | ").to_upper());
    console.println("{line.slice(2, 7)} {line.contains("beta")} {"ab".repeat(3)}");
    console.println("x\ny\r\nz\n".lines().debug());
    let mut sum = 0;
    for b of "hi!".to_bytes() {
        sum += b as i64;
    }
    console.println(sum);
    for b of "ok".bytes() {
        console.println(b);
    }
    for n of (Countdown { n: 3 }) {
        console.println(n);
    }
    let xs = [1, 2, 3, 4, 5, 6];
    let squares: string[] = xs.iter().filter(even).map(fun(n) = "{n * n}").collect();
    console.println(squares.debug());
    console.println("{xs.iter().sum()} {xs.iter().skip(2).take(3).count()} {xs.iter().fold(0, fun(a, n) = a + n)}");
    console.println("{xs.iter().any(fun(n) = n > 5)} {xs.iter().all(even)} {xs.iter().find(fun(n) = n > 3).debug()}");
    for p of xs.iter().enumerate().take(2) {
        console.println("{p.i}: {p.value}");
    }
    console.println(total(Countdown { n: 4 }));
    console.println(line.slice(5, 99));
}
"#;

const MORE: &str = r#"struct Count { n: i64, end: i64 }

impl Iter<i64> for Count {
    fun next(mut self): Option<i64> {
        if self.n >= self.end {
            return None;
        }
        self.n += 1;
        Some(self.n)
    }
}

fun first_big<I: Iter<i64>>(it: I, over: i64): i64 {
    for n of it {
        if n > over {
            return n;
        }
    }
    -1
}

fun main(console: Console) {
    console.println("a,,b,".split(",").debug());
    console.println([""].join("-").len);
    console.println("".lines().len);
    console.println("\t x \n".trim());
    let s = "hey";
    console.println("[{s.slice(0, 0)}][{s.slice(3, 3)}][{s.slice(1, 2)}]");
    let c = Count { n: 0, end: 5 };
    let mut seen = 0;
    for n of c {
        if n == 2 {
            continue;
        }
        if n == 4 {
            break;
        }
        seen += n;
    }
    console.println("{seen} {c.n}");
    outer: for a of (Count { n: 0, end: 3 }) {
        for b of (Count { n: 0, end: 3 }) {
            if a * b == 4 {
                break outer;
            }
            console.print("{a}{b} ");
        }
    }
    console.println("");
    let it: Iter<i64> = Count { n: 10, end: 12 };
    for n of it {
        console.print("{n} ");
    }
    console.println("");
    console.println(first_big(Count { n: 0, end: 9 }, 6));
    for (i, w) of range(0, 5).zip(["a", "b"].iter()) {
        console.print("{i}={w} ");
    }
    console.println("");
    let xs = [3, 1, 4, 1, 5];
    console.println(xs.iter().take_while(fun(n) = n < 4).collect().debug());
    console.println(xs.iter().flat_map(fun(n) = [n, n].iter()).count());
    console.println("{xs.iter().min().debug()} {xs.iter().max().debug()} {xs.iter().position(fun(n) = n == 4).debug()}");
    for p of xs.iter().enumerate().skip(3) {
        console.print("{p.i}:{p.value} ");
    }
    console.println("");
    let n: Option<i64>[] = xs.iter().map(fun(x) = None).take(2).collect();
    console.println(n.debug());
    let (tx, rx) = Chan<i64>.new(1);
    let (tx2, _rx2) = Chan<i64>.new(1);
    let same = tx;
    console.println("{tx.is(same)} {tx.is(tx2)} {rx.is(rx)}");
}
"#;

const UNWIND: &str = r#"struct Boom { n: i64 }

impl Iter<i64> for Boom {
    fun next(mut self): Option<i64> {
        self.n += 1;
        if self.n == 3 {
            panic("boom");
        }
        Some(self.n)
    }
}

fun main(console: Console) {
    defer console.println("left main");
    for n of (Boom { n: 0 }) {
        defer console.println("end of round {n}");
        console.println(n);
    }
}
"#;

#[test]
fn the_objective_runs_as_compiled_code() {
    // Nothing is left live: `ran` fails a run that ends holding objects.
    assert_eq!(ran(OBJECTIVE), ("[\"alpha\", \"beta\", \"\", \"gamma\"]\nALPHA | BETA |  | GAMMA\nalpha true ababab\n[\"x\", \"y\", \"z\"]\n242\n111\n107\n3\n2\n1\n[\"4\", \"16\", \"36\"]\n21 3 21\ntrue false Some(4)\n0: 1\n1: 2\n10\n".into(), 101));
}

#[test]
fn loops_helpers_slices_and_channels_behave_as_compiled() {
    assert_eq!(ran(MORE), ("[\"a\", \"\", \"b\", \"\"]\n0\n0\nx\n[][][e]\n4 0\n11 12 13 21 \n11 12 \n7\n0=a 1=b \n[3, 1]\n10\nSome(1) Some(5) Some(2)\n3:1 4:5 \n[None, None]\ntrue false true\n".into(), 0));
}

#[test]
fn a_panic_in_next_unwinds_through_the_loop() {
    assert_eq!(
        ran(UNWIND),
        (
            "1\nend of round 1\n2\nend of round 2\nleft main\n".into(),
            101
        )
    );
}

#[test]
fn slices_bytes_loops_and_helpers_print_by_name() {
    let printed = print(&bodies(OBJECTIVE));
    for pin in [
        " = slice _",
        " = bytes _",
        " = call Countdown.next@Iter<i64>(mut _",
        " = call own $prelude.iter_map<i64, string>.$own(",
        // `main` is done with each iterator it passes: `total` takes it.
        "fun total.$own(_1: Iter<i64>): i64",
        " = call dyn mut _",
    ] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
    let printed = print(&bodies(MORE));
    assert!(printed.contains(" = same _"), "{printed}");
}

#[test]
fn a_loop_copies_its_iterator_first() {
    let src = "struct C { n: i64 }\n\nimpl Iter<i64> for C {\n    fun next(mut self): Option<i64> {\n        self.n += 1;\n        if self.n > 2 { None } else { Some(self.n) }\n    }\n}\n\nfun main(console: Console) {\n    let c = C { n: 0 };\n    for n of c { console.println(n); }\n    console.println(c.n);\n}\n";
    assert_eq!(ran(src), ("1\n2\n0\n".into(), 0));
}

#[test]
fn a_char_iterator_runs() {
    let src =
        "fun main(console: Console) {\n    for c of \"ab\".chars() { console.println(c); }\n}\n";
    assert_eq!(ran(src), ("a\nb\n".into(), 0));
}
