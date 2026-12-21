//! The capabilities and the system's calls: lowered, never run.

use crate::mir::test_util::bodies;
use crate::mir::{Callee, Invalid, Op, Terminator, Ty, needs_system, print, verify};

const FILES: &str = "fun main(console: Console, fs: Fs) {\n\
        match fs.cwd().read_file(\"notes.txt\") {\n\
            .Ok(text) => console.println(text),\n\
            .Err(e) => console.println(\"no notes: {e}\"),\n\
        }\n\
    }\n";

/// The body named `name` in `printed`, up to the next blank line.
fn body_of<'a>(printed: &'a str, name: &str) -> &'a str {
    let at = printed
        .find(&format!("fun {name}("))
        .unwrap_or_else(|| panic!("{name} in\n{printed}"));
    let rest = &printed[at..];
    &rest[..rest.find("\n\n").unwrap_or(rest.len())]
}

#[test]
fn main_s_capabilities_lower_to_the_prelude_s_real_ones_and_their_system_calls() {
    let program = bodies(FILES);
    let printed = print(&program);
    assert!(
        printed.contains("table $prelude.$Fs as $prelude.Fs {"),
        "{printed}"
    );
    assert!(
        body_of(&printed, "$prelude.$Fs.cwd@Fs").contains("call os.dir_cwd()"),
        "{printed}"
    );
    assert!(
        body_of(&printed, "$prelude.$Dir.read_file@Dir")
            .contains("call os.dir_read_text(_1.h, _2)"),
        "{printed}"
    );
    for body in program.iter() {
        assert_eq!(verify(body), Ok(()), "{}", body.name);
    }
}

#[test]
fn a_folder_s_handle_is_counted_where_it_is_copied() {
    let printed = print(&bodies(FILES));
    let read_only = body_of(&printed, "$prelude.$Dir.read_only@Dir");
    assert!(
        read_only.contains("retain _1.h; _2 = $prelude.$ReadDir { h: _1.h }"),
        "{read_only}"
    );
}

#[test]
fn starting_a_program_gives_its_code_and_both_outputs() {
    let src = "fun main(console: Console, proc: Proc) {\n\
            match proc.run(\"true\", []) {\n\
                .Ok(out) => console.println(out.code),\n\
                .Err(e) => console.println(e),\n\
            }\n\
        }\n";
    let program = bodies(src);
    let (body, dest) = (program.iter())
        .find_map(|b| {
            b.blocks.iter().find_map(|block| match &block.terminator {
                Terminator::Call {
                    callee: Callee::Runtime(Op::Os(name), _),
                    dest,
                    ..
                } if name == "start" => Some((b, *dest)),
                _ => None,
            })
        })
        .expect("a call of `start`");
    let ty = &body.locals[dest.0 as usize].ty;
    assert_eq!(*ty, Ty::Enum("Result<(i32, u8[], u8[]), string>".into()));
}

#[test]
fn a_program_taking_a_capability_needs_the_system() {
    assert_eq!(
        needs_system(&bodies(FILES)),
        Some("`main` taking a `Fs`".into())
    );
    let console_only = "fun main(console: Console) { console.println(1); }\n";
    assert_eq!(needs_system(&bodies(console_only)), None);
}

#[test]
fn a_system_call_anywhere_needs_the_system() {
    let mut program = bodies(FILES);
    // As though `main` took only its `Console`, and a library reached the
    // system on its own.
    let main = program.iter_mut().find(|b| b.name == "main").expect("main");
    main.locals[2].ty = Ty::Interface("$prelude.Console".into());
    let what = needs_system(&program).expect("a system call");
    assert!(what.starts_with("`$os."), "{what}");
}

#[test]
fn the_verifier_rejects_a_system_call_it_does_not_know_or_miscounts() {
    let program = bodies(FILES);
    let cwd = (program.iter())
        .find(|b| b.name == "$prelude.$Fs.cwd@Fs")
        .expect("cwd");
    for (name, extra) in [("no_such_call", false), ("dir_cwd", true)] {
        let mut body = cwd.clone();
        let call = (body.blocks.iter_mut())
            .find_map(|b| match &mut b.terminator {
                Terminator::Call {
                    callee: callee @ Callee::Runtime(Op::Os(_), _),
                    args,
                    ..
                } => Some((callee, args)),
                _ => None,
            })
            .expect("a system call");
        *call.0 = Callee::Runtime(Op::Os(name.into()), 0);
        if extra {
            call.1
                .push(crate::mir::Operand::local(crate::mir::Local(1)));
        }
        assert!(
            matches!(verify(&body), Err(Invalid::System { name: n, .. }) if n == name),
            "{name}"
        );
    }
}

/// The whole of body `name` in `printed`, its blocks included.
fn whole<'a>(printed: &'a str, name: &str) -> &'a str {
    let at = printed
        .find(&format!("fun {name}("))
        .unwrap_or_else(|| panic!("{name} in\n{printed}"));
    let rest = &printed[at..];
    &rest[..rest[1..].find("\nfun ").map_or(rest.len(), |n| n + 1)]
}

#[test]
fn main_s_capabilities_are_listed_with_their_makers() {
    let printed = print(&bodies(FILES));
    let make = whole(&printed, "$prelude.$fs");
    assert!(make.contains("as $prelude.Fs via $prelude.$Fs"), "{make}");
    let console = whole(&printed, "$prelude.$console");
    assert!(
        console.contains("as $prelude.Console via $prelude.$Console"),
        "{console}"
    );
}

#[test]
fn a_line_is_read_by_the_real_console_s_own_method() {
    let src = "fun main(console: Console) {\n\
            console.println(console.read_line().debug());\n\
        }\n";
    let printed = print(&bodies(src));
    assert!(
        whole(&printed, "main").contains("call dyn _1.read_line()"),
        "{printed}"
    );
    let read = whole(&printed, "$prelude.$Console.read_line@Console");
    assert!(read.contains("call rt.read_line()"), "{read}");
    assert!(read.contains("string_from_utf8"), "{read}");
}
