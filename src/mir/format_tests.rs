//! Format specifiers and `format`, each program checked against what
//! compiled lughac prints running it.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const FORMATS: &str = r#"
struct P { x: i64 }

impl Display for P {
    fun show(self): string = "P{self.x}";
}

fun main(console: Console) {
    let pi = 3.14159;
    let n = 42;
    let small: f32 = 0.1;
    console.println("{pi:.2} |{n:>6}| |{n:<6}| |{n:^7}| {-42:05} {255:#06x} {"ann":*^9}");
    console.println("{-1 as i8:b} {255:X} {8:o} {8:#o} {5:#b} {-5:x} {200 as u8:#x}");
    console.println("|{"Zoë":<6}| |{'é':>3}| |{true:>6}| |{P { x: 7 }:>5}|");
    console.println("{2.5:.0} {0.125:.2} {1.0e300:.1} {small:.3} {small:>8} {-0.0:.1}");
    console.println("{1.0 / 0.0:.2} {-1.0 / 0.0:>6.1} {pi:08.3} {pi:+<9.1}");
    console.println(format("{} has {:>4} items, {{braces}} {:.1}", "box", 12, 2.25));
    console.println(format("[{:^6}] [{:x}]", "mid", 3054));
    let w = 3;
    console.println("{w:0>4} {w:<03}");
}
"#;

#[test]
fn specifiers_and_format_write_what_compiled_code_writes() {
    let printed = "3.14 |    42| |42    | |  42   | -0042 0x00ff ***ann***\n11111111 FF 10 0o10 0b101 fffffffffffffffb 0xc8\n|Zoë   | |  é| |  true| |   P7|\n2 0.12 1000000000000000052504760255204420248704468581108159154915854115511802457988908195786371375080447864043704443832883878176942523235360430575644792184786706982848387200926575803737830233794788090059368953234970799945081119038967640880074652742780142494579258788820056842838115669472196386865459400540160.0 0.100      0.1 -0.0\ninf   -inf 0003.142 3.1++++++\nbox has   12 items, {braces} 2.2\n[ mid  ] [bee]\n0003 3  \n";
    assert_eq!(ran(FORMATS), (printed.into(), 0));
}

#[test]
fn a_specifier_prints_as_written() {
    let src =
        "fun main(console: Console) { let n = 255; console.println(\"{n:#06x} {\"a\":*^5}\"); }\n";
    let printed = print(&bodies(src));
    for pin in ["format _", "as i64, \"#06x\"", "as string, \"*^5\""] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
}
