//! Interface values, each program checked against what compiled lughac
//! prints.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const OBJECTIVE: &str = r#"interface Named {
    fun name(self): string;
}

interface Shape: Named {
    fun area(self): f64;
    fun grow(mut self, k: f64);
    fun describe(self): string = "{self.name()} of area {self.area()}";
}

struct Circle { r: f64 }
struct Square { side: f64 }

impl Named for Circle { fun name(self): string = "circle"; }
impl Shape for Circle {
    fun area(self): f64 = 3.0 * self.r * self.r;
    fun grow(mut self, k: f64) { self.r *= k; }
}

impl Named for Square { fun name(self): string = "square"; }
impl Shape for Square {
    fun area(self): f64 = self.side * self.side;
    fun grow(mut self, k: f64) { self.side *= k; }
    fun describe(self): string = "a square, side {self.side}";
}

struct BadInput { line: i64 }
impl Display for BadInput { fun show(self): string = "bad input on line {self.line}"; }
impl Error for BadInput {}

fun total<T: Shape>(shapes: T[]): f64 {
    let mut sum = 0.0;
    for s of shapes {
        sum += s.area();
    }
    sum
}

fun names(xs: Named[]): string {
    let mut out = "";
    for x of xs {
        out += x.name() + " ";
    }
    out
}

fun parse(line: i64): Result<i64, Error> {
    if line > 2 {
        return Err(BadInput { line });
    }
    Ok(line * 10)
}

fun run(): Result<i64, Error> {
    let a = parse(1)?;
    let b = parse(3)?;
    Ok(a + b)
}

fun main(console: Console) {
    let mut shapes: Shape[] = [Circle { r: 1.0 }, Square { side: 2.0 }];
    for s of shapes {
        console.println(s.describe());
    }
    let mut copy = shapes[0];
    copy.grow(2.0);
    console.println("{copy.area()} {shapes[0].area()}");
    shapes[1].grow(3.0);
    console.println(total(shapes));
    let pets: Named[] = [shapes[0], shapes[1]];
    console.println(names(pets));
    for s of shapes {
        match s {
            c: Circle => console.println("circle with r {c.r}"),
            _: Square => console.println("some square"),
            _ => console.println("something else"),
        }
    }
    console.println(shapes.debug());
    match run() {
        .Ok(n) => console.println(n),
        .Err(e) => {
            console.println("error: {e}");
            match e {
                b: BadInput => console.println("line {b.line}"),
                _ => console.println("other"),
            }
        }
    }
}
"#;

const MORE: &str = r#"interface Named {
    fun name(self): string;
    fun greet(self): string = "hello, {self.name()}";
}

interface Pet: Named {
    fun sound(self): string;
    fun intro(self): string = "{self.greet()}, {self.sound()}";
}

interface Counter {
    fun bump(mut self, by: i64);
    fun count(self): i64;
    fun add(self, mut total: i64);
}

struct Dog { called: string }
struct Tally { n: i64 }

impl Named for Dog { fun name(self): string = self.called; }
impl Pet for Dog { fun sound(self): string = "woof"; }

impl Counter for Tally {
    fun bump(mut self, by: i64) {
        self.n += by;
        if self.n > 100 {
            panic("too many");
        }
    }
    fun count(self): i64 = self.n;
    fun add(self, mut total: i64) { total += self.n; }
}

fun loudest<T: Named>(xs: T[]): string {
    let mut out = "";
    for x of xs {
        out += x.greet() + ";";
    }
    out
}

fun widen<T: Pet>(x: T): Named = x;

fun tally(console: Console, c: Counter) {
    let mut c = c;
    defer console.println("count at the end: {c.count()}");
    c.bump(50);
    c.bump(60);
}

fun main(console: Console) {
    let d = Dog { called: "rex" };
    console.println(d.greet());
    let p: Pet = d;
    let n: Named = p;
    console.println("{p.intro()} / {n.greet()}");
    console.println(loudest([p, p]));
    console.println(widen(p).greet());
    let a: Counter = Tally { n: 1 };
    let mut b = a;
    b.bump(5);
    let mut total = 10;
    b.add(mut total);
    console.println("{a.count()} {b.count()} {total}");
    let found: Option<Counter> = Some(b);
    match found {
        .Some(t: Tally) if t.n > 3 => console.println("big tally {t.n}"),
        .Some(mut t: Tally) => {
            t.n = 0;
            console.println("small tally");
        }
        _ => console.println("none"),
    }
    console.println(found.debug());
    let e: Error = "plain" + "";
    console.println("{e} {to_string(e)} {e.show()}");
    tally(console, a);
}
"#;

#[test]
fn every_part_runs_as_compiled_code() {
    // Nothing is left live: `ran` fails a run that ends holding objects.
    let printed = "circle of area 3.0\na square, side 2.0\n12.0 3.0\n39.0\ncircle square \n\
                   circle with r 1.0\nsome square\n[Circle { r: 1.0 }, Square { side: 6.0 }]\n\
                   error: bad input on line 3\nline 3\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 0));
}

#[test]
fn defaults_upcasts_copies_and_patterns_behave_as_compiled() {
    // `b.bump` changes only `b`; the panic inside a `mut self` call
    // through a value leaves its change for the caller's `defer`.
    let printed = "hello, rex\nhello, rex, woof / hello, rex\nhello, rex;hello, rex;\nhello, rex\n\
                   1 6 16\nbig tally 6\nSome(Tally { n: 6 })\nplain plain plain\n\
                   count at the end: 111\n";
    assert_eq!(ran(MORE), (printed.into(), 101));
}

#[test]
fn tables_boxes_and_calls_through_values_print_by_name() {
    let printed = print(&bodies(OBJECTIVE));
    for pin in [
        "table Circle as Shape { name: Circle.name@Named, area: Circle.area@Shape, \
         grow: Circle.grow@Shape, describe: Shape.describe<Circle> }",
        "table Square as Shape { name: Square.name@Named, area: Square.area@Shape, \
         grow: Square.grow@Shape, describe: Square.describe@Shape }",
        "table BadInput as $prelude.Error { show: BadInput.show@Display }",
        "= box _2 as Shape via Circle",
        "= call dyn _12.describe() -> bb",
        "= call dyn mut _18.grow(const 2.0) -> bb",
        "= upcast _",
        "= holds _",
        " as Circle); release _",
        "fun Shape.describe<Circle>(_1: Circle): string",
    ] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
}

#[test]
fn a_generic_instance_at_an_interface_calls_through_its_values() {
    let printed = print(&bodies(OBJECTIVE));
    assert!(
        printed.contains("fun total<Shape>.$own(_1: Shape[]): f64"),
        "{printed}"
    );
    // `main` is done with its array, so the loop's owning instance runs.
    let total = printed
        .split("fun total<Shape>.$own")
        .nth(1)
        .expect("printed");
    assert!(total.contains("call dyn"), "{total}");
}
