//! The experimental MIR against the compiler: every `tests/programs/` case
//! that lowers fully is interpreted, and must print what the compiled
//! program prints and exit the same way. Cases the MIR can't lower yet
//! are counted, never failed.

// Only the runner's discovery is used here: running processes isn't.
#[allow(dead_code, unused_imports)]
mod support;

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
