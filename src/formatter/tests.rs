//! The style rules one by one, comments (62), verification
//! (63) and idempotence (64).

use super::{FormatError, format};

/// `src` formatted; panics on any error.
fn fmt(src: &str) -> String {
    format(src).unwrap_or_else(|e| panic!("{src:?}: {e}"))
}

/// Asserts `src` formats to `want`, and `want` to itself.
fn check(src: &str, want: &str) {
    assert_eq!(fmt(src), want);
    assert_eq!(fmt(want), want, "not idempotent");
}

#[test]
fn spaces_around_operators_after_commas_and_colons() {
    check(
        "fun  add(a:i64,b :i64):i64{a+b*2}",
        "fun add(a: i64, b: i64): i64 {\n    a + b * 2\n}\n",
    );
    check(
        "fun f(){let mut x:i64=1;x+=2;}",
        "fun f() {\n    let mut x: i64 = 1;\n    x += 2;\n}\n",
    );
}

#[test]
fn a_tuple_index_drops_its_parentheses() {
    check(
        "fun f() { g[(1, 2)] = m[ 0,1 ]; }",
        "fun f() {\n    g[1, 2] = m[0, 1];\n}\n",
    );
}

#[test]
fn an_expression_body_stays_on_its_line() {
    check("fun two():i64=2;", "fun two(): i64 = 2;\n");
}

#[test]
fn blocks_indent_four_spaces_and_nest() {
    check(
        "fun f(){while true{if x{break;}}}",
        "fun f() {\n    while true {\n        if x {\n            break;\n        }\n    }\n}\n",
    );
    check("fun f(){}", "fun f() {}\n");
}

#[test]
fn if_else_chains_keep_else_on_the_closing_line() {
    check(
        "fun f(console: Console, x:i64):i64{if x<0{console.print(1);1}else if x==0{2}else{3}}",
        "fun f(console: Console, x: i64): i64 {\n    if x < 0 {\n        console.print(1);\n        1\n    } else if x == 0 {\n        2\n    } else {\n        3\n    }\n}\n",
    );
}

#[test]
fn blocking_externs_keep_the_word() {
    check(
        "extern  blocking fun q(id:i64):i64;\nextern blocking \"sqlite3_step\" fun step(id:i64);",
        "extern blocking fun q(id: i64): i64;\nextern blocking \"sqlite3_step\" fun step(id: i64);\n",
    );
}

#[test]
fn out_parameters_and_arguments_keep_out() {
    check(
        "extern fun f(c:i64,out n:u64):bool;\nfun g(){let mut n:u64=0;f(1,out n);}",
        "extern fun f(c: i64, out n: u64): bool;\nfun g() {\n    let mut n: u64 = 0;\n    f(1, out n);\n}\n",
    );
    check(
        "extern union U{a:i32,b:f64}\nextern fun h(ptr u:U,mut n:u64,xs:u8[]);\nfun g(){h(ptr u,mut n,xs);}",
        "extern union U {\n    a: i32,\n    b: f64,\n}\nextern fun h(ptr u: U, mut n: u64, xs: u8[]);\nfun g() {\n    h(ptr u, mut n, xs);\n}\n",
    );
}

#[test]
fn constants_print_on_one_line() {
    check(
        "public   const N:i64=1+2;\nconst XS:i64[]=[1,2];",
        "public const N: i64 = 1 + 2;\nconst XS: i64[] = [1, 2];\n",
    );
}

#[test]
fn unit_prints_as_written() {
    check(
        "fun f(u:( )):Result<(),string>{let x:()=( );Ok(())}",
        "fun f(u: ()): Result<(), string> {\n    let x: () = ();\n    Ok(())\n}\n",
    );
}

#[test]
fn an_if_whose_branches_are_values_stays_on_one_line_when_it_fits() {
    check(
        "fun f(c:bool):i64{let y=if c{1}else{2};if c{y}else if d{2}else{3}}",
        "fun f(c: bool): i64 {\n    let y = if c { 1 } else { 2 };\n    if c { y } else if d { 2 } else { 3 }\n}\n",
    );
    check(
        "fun g(c:bool):string=if c{\"yes\"}else{\"no\"};",
        "fun g(c: bool): string = if c { \"yes\" } else { \"no\" };\n",
    );
    // Too long for one line: every branch breaks.
    let long = "a_rather_long_name_for_a_value_here + another_long_name_to_add";
    check(
        &format!("fun h(c:bool):i64{{let y=if c{{{long}}}else{{{long}}};y}}"),
        &format!(
            "fun h(c: bool): i64 {{\n    let y = if c {{\n        {long}\n    }} else {{\n        {long}\n    }};\n    y\n}}\n"
        ),
    );
    // Without `else`, with a statement, or with a comment: broken.
    check(
        "fun k(){if c{x();}}",
        "fun k() {\n    if c {\n        x();\n    }\n}\n",
    );
    check(
        "fun m():i64{if c{1 // one\n}else{2}}",
        "fun m(): i64 {\n    if c {\n        1 // one\n    } else {\n        2\n    }\n}\n",
    );
}

#[test]
fn a_list_too_wide_breaks_one_element_per_line_with_a_trailing_comma() {
    let src = "fun f(){compute(first_value_here,second_value_here,third_value_here,fourth_value_here,fifth_value_here);}";
    check(
        src,
        "fun f() {\n    compute(\n        first_value_here,\n        second_value_here,\n        third_value_here,\n        fourth_value_here,\n        fifth_value_here,\n    );\n}\n",
    );
    // A short list keeps a trailing comma, and so stays broken.
    check(
        "fun f(){g(1,2,);}",
        "fun f() {\n    g(\n        1,\n        2,\n    );\n}\n",
    );
    check(
        "fun f(){let p=Point{x:1,y:2};let xs=[1,2];let t=(1,2);}",
        "fun f() {\n    let p = Point { x: 1, y: 2 };\n    let xs = [1, 2];\n    let t = (1, 2);\n}\n",
    );
}

#[test]
fn parentheses_only_where_precedence_needs_them() {
    check(
        "fun f(){let a=(b+c)*d;let e=(b*c)+d;let g=b-(c-d);let h=(b-c)-d;let i=-(b+c);let j=(a as i64)+1;}",
        "fun f() {\n    let a = (b + c) * d;\n    let e = b * c + d;\n    let g = b - (c - d);\n    let h = b - c - d;\n    let i = -(b + c);\n    let j = a as i64 + 1;\n}\n",
    );
    check(
        "fun f(){let a=((x));let b=(a<b)==c;let c=(a+b) as i64;}",
        "fun f() {\n    let a = x;\n    let b = a < b == c;\n    let c = (a + b) as i64;\n}\n",
    );
}

#[test]
fn literals_and_names_are_kept_as_written() {
    check(
        "fun f(){let a=0xFF;let b=1_000;let c=\"a\\n{b}\";let d='\\u{1F600}';let e=1.5e3;}",
        "fun f() {\n    let a = 0xFF;\n    let b = 1_000;\n    let c = \"a\\n{b}\";\n    let d = '\\u{1F600}';\n    let e = 1.5e3;\n}\n",
    );
    check(
        "fun f(console: Console){console.print(format(\"{:>4}\",x));}",
        "fun f(console: Console) {\n    console.print(format(\"{:>4}\", x));\n}\n",
    );
}

#[test]
fn blank_lines_collapse_to_one_and_none_open_or_close_a_block() {
    check(
        "fun f(){\n\n  let a=1;\n\n\n\n  let b=2;\n  let c=3;\n\n}\n\n\n\nfun g(){}",
        "fun f() {\n    let a = 1;\n\n    let b = 2;\n    let c = 3;\n}\n\nfun g() {}\n",
    );
    // Items written without a blank line between them stay that way.
    check("fun f(){}\nfun g(){}", "fun f() {}\nfun g() {}\n");
}

#[test]
fn match_arms_one_per_line_commas_except_after_blocks() {
    check(
        "fun f(s:Shape):f64{match s{.Circle(r)=>3.14*r*r,.Dot if x=>{0.0}_=>1.0}}",
        "fun f(s: Shape): f64 {\n    match s {\n        .Circle(r) => 3.14 * r * r,\n        .Dot if x => {\n            0.0\n        }\n        _ => 1.0,\n    }\n}\n",
    );
    check(
        "fun f(){match p{(a,mut b)|(b,a)=>1,x:Circle=>2,-1=>3,\"s\"=>4,.V()=>5}}",
        "fun f() {\n    match p {\n        (a, mut b) | (b, a) => 1,\n        x: Circle => 2,\n        -1 => 3,\n        \"s\" => 4,\n        .V() => 5,\n    }\n}\n",
    );
}

#[test]
fn closures_keep_their_body_form() {
    check(
        "fun f(){let g=fun(x:i64):i64=x+1;let h=fun(y){y};}",
        "fun f() {\n    let g = fun(x: i64): i64 = x + 1;\n    let h = fun(y) {\n        y\n    };\n}\n",
    );
}

#[test]
fn declarations_struct_enum_impl_interface_extern_import() {
    check(
        "import a.b as c;public import m{X,y as z};public import r{*};\nstruct P<T>{private x:T,y:i64}\nenum E{A,B(i64,string)}",
        "import a.b as c;\npublic import m { X, y as z };\npublic import r { * };\nstruct P<T> {\n    private x: T,\n    y: i64,\n}\nenum E {\n    A,\n    B(i64, string),\n}\n",
    );
    check(
        "impl<T> Stack<T>{fun push(mut self,x:T){}\nfun len(self):i64=0;}",
        "impl<T> Stack<T> {\n    fun push(mut self, x: T) {}\n    fun len(self): i64 = 0;\n}\n",
    );
    check(
        "interface Shape<T:Eq+Ord>{fun area(self):f64;fun name(self):string{\"s\"}}\nextern fun abs(x:i32):i32;",
        "interface Shape<T: Eq + Ord> {\n    fun area(self): f64;\n    fun name(self): string {\n        \"s\"\n    }\n}\nextern fun abs(x: i32): i32;\n",
    );
}

#[test]
fn self_and_types_print_as_written() {
    check(
        "impl Point{fun o():Self=Self{x:0};fun f(a:Option<i64>[],b:m.T<i64>,c:(i64,bool),d:fun(i64):bool,e:(fun():i64[])[]){}}",
        "impl Point {\n    fun o(): Self = Self { x: 0 };\n    fun f(a: Option<i64>[], b: m.T<i64>, c: (i64, bool), d: fun(i64): bool, e: (fun(): i64[])[]) {}\n}\n",
    );
}

#[test]
fn statements_loops_and_lets() {
    check(
        "fun f(){for i in 0..n{}for j in 0..=n{}for x of xs{}for y of mut ys{}for (i,w) of zs{}let (a,b)=t;let .Some(v)=o else{return;};while let .Some(x)=it.next(){}if let .Ok(v)=r{}}",
        "fun f() {\n    for i in 0..n {}\n    for j in 0..=n {}\n    for x of xs {}\n    for y of mut ys {}\n    for (i, w) of zs {}\n    let (a, b) = t;\n    let .Some(v) = o else {\n        return;\n    };\n    while let .Some(x) = it.next() {}\n    if let .Ok(v) = r {}\n}\n",
    );
    check(
        "fun f():i64{x?.y[0];return 1;}",
        "fun f(): i64 {\n    x?.y[0];\n    return 1;\n}\n",
    );
}

#[test]
fn leading_trailing_and_doc_comments_stay_attached() {
    check(
        "// top\nfun f(){\n// before a\nlet a=1; // after a\n  /* dangling */\n}\n/** Docs.\n * @returns two\n */\nfun g():i64=2; // end",
        "// top\nfun f() {\n    // before a\n    let a = 1; // after a\n    /* dangling */\n}\n/** Docs.\n * @returns two\n */\nfun g(): i64 = 2; // end\n",
    );
    check(
        "struct S{\n// the x\nx:i64, // x!\ny:i64\n}\nenum E{\nA, // a\n// b\nB\n}",
        "struct S {\n    // the x\n    x: i64, // x!\n    y: i64,\n}\nenum E {\n    A, // a\n    // b\n    B,\n}\n",
    );
}

#[test]
fn a_comment_inside_an_expression_keeps_its_statement_verbatim() {
    let src = "fun f() {\n  let a = g(1, // one\n            2);\n  let  b=2;\n}\n";
    check(
        src,
        "fun f() {\n    let a = g(1, // one\n              2);\n    let b = 2;\n}\n",
    );
}

#[test]
fn a_test_attribute_goes_on_its_own_line() {
    check(
        "@test   fun adds(){assert(1+1==2);}",
        "@test\nfun adds() {\n    assert(1 + 1 == 2);\n}\n",
    );
    check(
        "// t\n@test private fun f() {}",
        "// t\n@test\nprivate fun f() {}\n",
    );
}

#[test]
fn syntax_errors_are_reported_not_formatted() {
    assert!(matches!(format("fun f( {"), Err(FormatError::Syntax(_))));
}

#[test]
fn verification_catches_a_printer_fault_and_lost_comments() {
    let original = "fun f(){a-(b-c);} // c";
    // A faulty printer that drops the parentheses.
    let wrong = "fun f() {\n    a - b - c;\n} // c\n";
    assert!(matches!(
        super::verify::verify(original, wrong, false),
        Err(FormatError::Unsafe(_))
    ));
    let lost = "fun f() {\n    a - (b - c);\n}\n";
    assert!(matches!(
        super::verify::verify(original, lost, false),
        Err(FormatError::Unsafe(_))
    ));
    assert!(
        super::verify::verify(original, "fun f() {\n    a - (b - c);\n} // c\n", false).is_ok()
    );
}

#[test]
fn extern_types_renamed_externs_and_callbacks() {
    check(
        "public   extern type  Win ;\nextern \"g_connect\"  fun on(w:Win,f:fun(Win,data),u:data,d:release):u64;",
        "public extern type Win;\nextern \"g_connect\" fun on(w: Win, f: fun(Win, data), u: data, d: release): u64;\n",
    );
}

#[test]
fn extern_structs() {
    check(
        "public  extern   struct Color{r:u8,g:u8,b:u8,a:u8}",
        "public extern struct Color {\n    r: u8,\n    g: u8,\n    b: u8,\n    a: u8,\n}\n",
    );
}

#[test]
fn spawn_prints_its_call() {
    check(
        "fun f(){let t=spawn  work(1,2);spawn fun(){g();}();}",
        "fun f() {\n    let t = spawn work(1, 2);\n    spawn fun() {\n        g();\n    }();\n}\n",
    );
    check(
        "fun f(){let n=(spawn g()).join();}",
        "fun f() {\n    let n = (spawn g()).join();\n}\n",
    );
}

#[test]
fn select_arms_print_one_per_line() {
    check(
        "fun f(){select{m=inbox.recv()=>m,out.send(42)=>{done();}after(500)=>1,default=>2}}",
        "fun f() {\n    select {\n        m = inbox.recv() => m,\n        out.send(42) => {\n            done();\n        }\n        after(500) => 1,\n        default => 2,\n    }\n}\n",
    );
}

#[test]
fn struct_update() {
    check(
        "fun f(){let a=P{x:1,..p};}",
        "fun f() {\n    let a = P { x: 1, ..p };\n}\n",
    );
}

#[test]
fn actors_keep_fields_and_methods_in_order() {
    check(
        "public actor Counter{count:i64,fun add(mut self,n:i64){self.count+=n;}label:string,fun get(self):i64=self.count;}",
        "public actor Counter {\n    count: i64,\n    fun add(mut self, n: i64) {\n        self.count += n;\n    }\n    label: string,\n    fun get(self): i64 = self.count;\n}\n",
    );
    check(
        "fun main(){let c=spawn Counter{count:0};}",
        "fun main() {\n    let c = spawn Counter { count: 0 };\n}\n",
    );
    check(
        "actor Log mailbox 10_000{n:i64}",
        "actor Log mailbox 10_000 {\n    n: i64,\n}\n",
    );
}

#[test]
fn a_block_arm_keeps_its_comma_before_a_tuple_or_negative_pattern() {
    // Without the comma, `{ 1 } (a, _)` would read as a call and `{ 1 } -1`
    // as a subtraction.
    check(
        "fun f(x:i64,y:i64):i64=match (x,y){(0,_)=>{1},(a,_)=>a,};",
        "fun f(x: i64, y: i64): i64 = match (x, y) {\n    (0, _) => {\n        1\n    },\n    (a, _) => a,\n};\n",
    );
    check(
        "fun f(x:i64):i64=match x{0=>{1},-1=>2,_=>{3}};",
        "fun f(x: i64): i64 = match x {\n    0 => {\n        1\n    },\n    -1 => 2,\n    _ => {\n        3\n    }\n};\n",
    );
}

#[test]
fn character_range_and_constant_patterns_keep_their_spelling() {
    check(
        "fun f(c:char):i64=match c{'\\n'|' '=>0,'0'..='9'=>1,'a' .. 'z'=>2,== TAB=>3,.Some(== m.MAX)=>4,_=>5};",
        "fun f(c: char): i64 = match c {\n    '\\n' | ' ' => 0,\n    '0'..='9' => 1,\n    'a'..'z' => 2,\n    == TAB => 3,\n    .Some(== m.MAX) => 4,\n    _ => 5,\n};\n",
    );
    check(
        "fun f(n:i64):i64=match n{-9..=-1=>0,0x10..=0xff=>1,_=>2};",
        "fun f(n: i64): i64 = match n {\n    -9..=-1 => 0,\n    0x10..=0xff => 1,\n    _ => 2,\n};\n",
    );
}

#[test]
fn a_trailing_array_hugs_the_call() {
    check(
        "fun view(m:Model):View<Msg> = column([text(\"Clicked {m.count} times\"), button(\"Add\", Msg.Add), button(\"Reset\", Msg.Reset)]);",
        "fun view(m: Model): View<Msg> = column([\n    text(\"Clicked {m.count} times\"),\n    button(\"Add\", Msg.Add),\n    button(\"Reset\", Msg.Reset),\n]);\n",
    );
}

#[test]
fn hugging_nests_and_keeps_a_method_chain() {
    check(
        "fun view(m:Model):View<Msg> = column([text(\"Clicked {m.count} times\"), row([button(\"Add\", Msg.Add), button(\"Reset\", Msg.Reset).disabled(m.count == 0)])]).padding(24);",
        "fun view(m: Model): View<Msg> = column([\n    text(\"Clicked {m.count} times\"),\n    row([button(\"Add\", Msg.Add), button(\"Reset\", Msg.Reset).disabled(m.count == 0)]),\n]).padding(24);\n",
    );
}

#[test]
fn a_trailing_struct_literal_hugs_the_call() {
    check(
        "fun f(){draw_rectangle_with_a_long_name(Rectangle{x:100.0,y:200.0,width:300.0,height:400.0,label:\"a box\"});}",
        "fun f() {\n    draw_rectangle_with_a_long_name(Rectangle {\n        x: 100.0,\n        y: 200.0,\n        width: 300.0,\n        height: 400.0,\n        label: \"a box\",\n    });\n}\n",
    );
}

#[test]
fn no_hugging_when_the_earlier_arguments_dont_fit() {
    let long = "a_very_long_argument_name_that_takes_up_most_of_the_line_on_its_own_and_then_some_more_xyzzy";
    check(
        &format!("fun f(){{g({long},[1,2]);}}"),
        &format!("fun f() {{\n    g(\n        {long},\n        [1, 2],\n    );\n}}\n"),
    );
}

#[test]
fn a_header_stays_whole_while_its_body_can_break() {
    check(
        "fun total(xs:i64[]):i64 = xs.iter().fold(0, fun(a, b) = a + b) + another_long_function(xs, 1, 2, 3);",
        "fun total(xs: i64[]): i64 = xs.iter().fold(0, fun(a, b) = a + b) + another_long_function(\n    xs,\n    1,\n    2,\n    3,\n);\n",
    );
}

#[test]
fn defer_keeps_its_statement_or_block() {
    check(
        "fun f(console: Console){defer  console.println(1);defer{g();};defer if c {g();}}",
        "fun f(console: Console) {\n    defer console.println(1);\n    defer {\n        g();\n    }\n    defer if c {\n        g();\n    }\n}\n",
    );
}

#[test]
fn defer_keeps_an_assignment_prp_183() {
    check(
        "fun f(){defer n+=1;defer xs[0]=2;}",
        "fun f() {\n    defer n += 1;\n    defer xs[0] = 2;\n}\n",
    );
}

#[test]
fn loops_and_labels_v17_m152() {
    check(
        "fun f(){let x=a:loop{break a 1;};outer:  for i in 0..3{continue outer;}w:while c{break w;}loop{break;}}",
        "fun f() {\n    let x = a: loop {\n        break a 1;\n    };\n    outer: for i in 0..3 {\n        continue outer;\n    }\n    w: while c {\n        break w;\n    }\n    loop {\n        break;\n    }\n}\n",
    );
}

#[test]
fn a_block_for_a_built_in_type_keeps_its_parameters_first() {
    check(
        "impl<T:Show>Show for T[]{fun show(self):string=\"a\";}\nimpl Show for (Point,i64){fun show(self):string=\"p\";}\n",
        "impl<T: Show> Show for T[] {\n    fun show(self): string = \"a\";\n}\nimpl Show for (Point, i64) {\n    fun show(self): string = \"p\";\n}\n",
    );
}

#[test]
fn caller_location_goes_on_its_own_line() {
    check(
        "@caller_location fun f(n: i64): i64 { if n < 0 { panic(\"no\"); } n }\nimpl P {\n    @caller_location fun g(self) {}\n}\n",
        "@caller_location\nfun f(n: i64): i64 {\n    if n < 0 {\n        panic(\"no\");\n    }\n    n\n}\nimpl P {\n    @caller_location\n    fun g(self) {}\n}\n",
    );
}

#[test]
fn written_type_arguments_are_kept() {
    check(
        "fun f(){let a=pick<string,_>([]);let s=Stack<i64>.new();let p=m.Pair<u8>{a:1};let w=xs.map<string>(g);}",
        "fun f() {\n    let a = pick<string, _>([]);\n    let s = Stack<i64>.new();\n    let p = m.Pair<u8> { a: 1 };\n    let w = xs.map<string>(g);\n}\n",
    );
}

#[test]
fn collection_literals_keep_their_elements() {
    check(
        "fun f(){let m=Map{\"a\":1,k:2};let s=Set{1,2};let e=Map<string,i64>{};let p=P{x:1,..q};}",
        "fun f() {\n    let m = Map { \"a\": 1, k: 2 };\n    let s = Set { 1, 2 };\n    let e = Map<string, i64> {};\n    let p = P { x: 1, ..q };\n}\n",
    );
}

#[test]
fn scope_settings_keep_their_values_where_the_parser_reads_them() {
    check(
        "fun f(){let r=scope s within 5 limit 2 independent(g){};}",
        "fun f() {\n    let r = scope s within 5 limit 2 independent(g) {};\n}\n",
    );
    // A word the checker refuses a value for still formats as it parses.
    check(
        "fun f(){let q=scope t pinned(1){};}",
        "fun f() {\n    let q = scope t pinned(1) {};\n}\n",
    );
}
