//! `lughac` run in a test's folder, with `HOME` there and the environment
//! a test gives.

use std::path::Path;
use std::process::{Command, Output};

/// `lughac` with `args` in `cwd`, `HOME` there and `env` set.
pub fn lughac(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
    command.args(args).current_dir(cwd).env("HOME", cwd);
    for (name, value) in env {
        command.env(name, value);
    }
    command.output().expect("lughac runs")
}
