use crate::mir::test_util::{bodies, lowered, ran};

const OBJECTIVE: &str = "interface Shape {\n    fun area(self): f64;\n    fun name(self): string;\n}\n\nstruct Circle { r: f64 }\nstruct Rect { w: f64, h: f64 }\n\nimpl Circle {\n    fun new(r: f64): Circle = Circle { r: r };\n}\n\nimpl Shape for Circle {\n    fun area(self): f64 = 3.0 * self.r * self.r;\n    fun name(self): string = \"circle\";\n}\n\nimpl Shape for Rect {\n    fun area(self): f64 = self.w * self.h;\n    fun name(self): string = \"rect\";\n}\n\nstruct Stack<T> { items: T[] }\n\nimpl<T> Stack<T> {\n    fun size(self): i64 = self.items.len;\n    fun top(self): Option<T> = if self.items.len > 0 { Some(self.items[self.items.len - 1]) } else { None };\n}\n\nfun describe<S: Shape>(s: S): string = s.name() + \" {s.area()}\";\n\nfun main(console: Console) {\n    let c = Circle.new(2.0);\n    console.println(c.area());\n    console.println(describe(c));\n    console.println(describe(Rect { w: 2.0, h: 3.5 }));\n    console.println(Shape.area(Rect { w: 1.0, h: 0.5 }));\n    let s = Stack { items: [\"a\" + \"b\", \"c\"] };\n    console.println(s.size());\n    console.println(s.top().debug());\n}\n";

#[test]
fn methods_run_as_compiled_code_and_are_named_as_their_symbols() {
    let printed = "12.0\ncircle 12.0\nrect 7.0\n0.5\n2\nSome(\"c\")\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 0));
    let names: Vec<String> = bodies(OBJECTIVE).into_iter().map(|b| b.name).collect();
    for name in [
        "Circle.new",
        "Circle.area@Shape",
        "describe<Rect>",
        "Rect.name@Shape",
        "Stack<string>.top",
    ] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
}

#[test]
fn methods_call_methods_and_generic_methods_take_their_own_arguments() {
    let src = "struct Name { first: string, last: string }\n\
               impl Name { fun full(self): string = self.first + \" \" + self.last; \
               fun shout(self): string = self.full() + \"!\"; }\n\
               struct Box<T> { item: T }\n\
               impl<T> Box<T> { fun with<U>(self, other: U): (T, U) = (self.item, other); }\n\
               fun main(console: Console) { \
               let n = Name { first: \"Ada\" + \"\", last: \"L\" + \"\" }; console.println(n.shout()); \
               let b = Box { item: \"x\" + \"\" }; console.println(b.with(2.5).debug()); }";
    assert_eq!(ran(src), ("Ada L!\n(\"x\", 2.5)\n".into(), 0));
    let names: Vec<String> = bodies(src).into_iter().map(|b| b.name).collect();
    assert!(
        names.contains(&"Box<string>.with<f64>".to_string()),
        "{names:?}"
    );
}

#[test]
fn one_generic_function_reaches_two_types_implementations() {
    let src = "interface Label { fun label(self): string; }\n\
               struct A { n: i64 }\nenum B { One, Two(string) }\n\
               impl Label for A { fun label(self): string = \"A{self.n}\"; }\n\
               impl Label for B { fun label(self): string = match self { .One => \"one\", .Two(s) => s + \"!\" }; }\n\
               fun both<X: Label, Y: Label>(x: X, y: Y): string = x.label() + y.label();\n\
               fun main(console: Console) { console.println(both(A { n: 1 }, B.Two(\"t\" + \"\"))); \
               console.println(Label.label(B.One)); }";
    assert_eq!(ran(src), ("A1t!\none\n".into(), 0));
}

#[test]
fn a_mut_self_method_stays_unsupported() {
    let src = "struct C { n: i64 }\nimpl C { fun bump(mut self) { self.n += 1; } }\n\
               fun main(console: Console) { let mut c = C { n: 0 }; c.bump(); console.println(c.n); }";
    match lowered(src) {
        Err(e) => assert_eq!(e.what, "a `mut self` method"),
        Ok(b) => panic!("lowered: {}", crate::mir::print(&b)),
    }
}
