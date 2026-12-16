//! `char`, each program checked against what compiled lughac prints.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const OBJECTIVE: &str = r#"const QUOTE: char = '"';

fun kind(c: char): string = match c {
    'a'..='z' => "lower",
    'A'..='Z' => "upper",
    '0'..='9' => "digit",
    ' ' | '\t' => "space",
    c if c == QUOTE => "quote",
    _ => "other",
};

struct Glyph { c: char, n: u32 }

fun main(console: Console) {
    let text = "Zoë said \"hi\" 2x 😀";
    let mut kinds: string[] = [];
    for c of text.chars() {
        kinds.push(kind(c));
    }
    console.println(kinds.join(","));
    console.println("{text.len} bytes, {text.char_count()} chars");
    let e = 'é';
    console.println(e);
    console.println("[{e}] {e.to_upper()} {'Q'.to_lower()} {'ß'.to_upper()}");
    console.println("{e as u32} {'A' as i64} {(65 as u8) as char}");
    console.println("{e < 'z'} {'a' == 'a'} {e.is_alphabetic()} {'7'.is_digit()}");
    console.println(['a', '\n', '\'', '😀'].debug());
    console.println((Glyph { c: 'x', n: 'x' as u32 }).debug());
    console.println("{char_from(128512).debug()} {char_from(55296).debug()} {(9731 as u32).try_into<char>().debug()}");
    console.println(to_string('q') + "!");
    let letters: char[] = "héllo".chars().filter(fun(c) = c != 'l').collect();
    console.println(letters.debug());
    console.println("{['b', 'a', 'c'].iter().max().debug()} {kind(QUOTE)}");
}
"#;

const EDGES: &str = r#"fun digit(c: char): string = match c {
    '0'..'5' => "low",
    '5' | '6' | '7' | '8' | '9' => "high",
    c if c.is_whitespace() => "blank",
    _ => "not",
};

fun main(console: Console) {
    console.println(['\'', '\\', '\n', '\t', '\r', '\0', '\u{1}', '\u{1F}', ' ', '"', '𝄞'].debug());
    console.println("{digit('4')} {digit('5')} {digit('\t')} {digit('x')}");
    let ns: i64[] = [55295, 55296, 57343, 57344, 1114111, 1114112, -1];
    for n of ns {
        console.print("{n.try_into<char>().debug()} ");
    }
    console.println("");
    match string_from_utf8([104, 255, 105]) {
        .Ok(s) => console.println(s),
        .Err(e) => console.println(e),
    }
    for c of "aé€𝄞" {
        console.print("{c} ");
    }
    console.println("");
    for c of "aé€𝄞".chars() {
        console.print("{c as u32} ");
    }
    console.println("");
    console.println(Some('z').debug());
    console.println(('a', "b").debug());
}
"#;

#[test]
fn the_objective_runs_as_compiled_code() {
    // Nothing is left live: `ran` fails a run that ends holding objects.
    assert_eq!(ran(OBJECTIVE), ("upper,lower,other,space,lower,lower,lower,lower,space,quote,lower,lower,quote,space,digit,lower,space,other\n22 bytes, 18 chars\né\n[é] É q ß\n233 65 A\nfalse true true true\n['a', '\\n', '\\'', '😀']\nGlyph { c: 'x', n: 120 }\nSome('😀') None Some('☃')\nq!\n['h', 'é', 'o']\nSome('c') quote\n".into(), 0));
}

#[test]
fn escapes_ranges_conversions_and_decoding_behave_as_compiled() {
    assert_eq!(ran(EDGES), ("['\\'', '\\\\', '\\n', '\\t', '\\r', '\\0', '\\u{01}', '\\u{1f}', ' ', '\"', '𝄞']\nlow high blank not\nSome('퟿') None None Some('') Some('􏿿') None None \ninvalid UTF-8 at byte 1\n97 195 169 226 130 172 240 157 132 158 \n97 233 8364 119070 \nSome('z')\n('a', \"b\")\n".into(), 0));
}

#[test]
fn chars_print_as_constants_casts_and_quotes() {
    let printed = print(&bodies(OBJECTIVE));
    for pin in ["const 'é'", "const '\"'", " as u32", " = char _"] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
    let printed = print(&bodies(EDGES));
    assert!(printed.contains("const '\\n'"), "{printed}");
}

#[test]
fn a_char_through_a_debug_bound_is_quoted() {
    let src = "fun shown<T: Debug>(x: T): string = x.debug();\n\n\
               fun main(console: Console) {\n    console.println(shown('\\''));\n}\n";
    assert_eq!(ran(src), ("'\\''\n".into(), 0));
}
