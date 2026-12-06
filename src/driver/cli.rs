//! `lughac`'s command line: the commands, their options and the values
//! they take, as clap reads them. `dispatch` (in the module above) acts on them.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::codegen::{Cpu, Instruments, OptLevel, Target};
use crate::modules::fetch::Mode;

#[derive(Parser)]
#[command(name = "lughac", version, about = "The Lugha compiler")]
pub(super) struct Cli {
    #[command(subcommand)]
    pub(super) command: Command,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Compile and link an executable
    Build {
        /// The program: a `.la` file, or a name from `[programs]` in `lugha.toml` [default: the first listed]
        #[arg(value_name = "PROGRAM")]
        program: Option<PathBuf>,
        /// The main file `program` names, once picked.
        #[arg(skip)]
        file: PathBuf,
        /// Output path [default: the file name without its extension]
        #[arg(short = 'o', value_name = "OUT")]
        output: Option<PathBuf>,
        /// Print one intermediate stage to stdout and stop
        #[arg(long, value_enum)]
        emit: Option<Emit>,
        /// The platform to build for [default: this machine]
        #[arg(long, value_enum)]
        target: Option<TargetArg>,
        /// A shared library of the functions C calls (`extern fun … { … }`), with a C header
        #[arg(long)]
        shared: bool,
        /// With `--shared`: Kotlin's or Java's door too, the class `com.example.Words` and its JNI glue
        #[arg(long, value_name = "CLASS", requires = "shared")]
        jni: Option<String>,
        /// With `--jni`: the class's source language [default: kotlin]
        #[arg(long, value_enum, requires = "jni")]
        jni_lang: Option<JniLang>,
        #[command(flatten)]
        options: Options,
    },
    /// Build to a temporary file and run it
    Run {
        /// The program: a `.la` file, or a name from `[programs]` in `lugha.toml` [default: the first listed]
        #[arg(value_name = "PROGRAM")]
        program: Option<PathBuf>,
        /// The main file `program` names, once picked.
        #[arg(skip)]
        file: PathBuf,
        /// The platform to build for, run under qemu for another CPU [default: this machine]
        #[arg(long, value_enum)]
        target: Option<TargetArg>,
        #[command(flatten)]
        options: Options,
        /// Arguments for the program, after `--` (read with `args()`)
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Lex, parse and type-check only, reporting errors
    Check {
        /// The program: a `.la` file, or a name from `[programs]` in `lugha.toml` [default: the first listed]
        #[arg(value_name = "PROGRAM")]
        program: Option<PathBuf>,
        /// The main file `program` names, once picked.
        #[arg(skip)]
        file: PathBuf,
        /// Diagnostic format
        #[arg(long, value_enum, default_value = "human")]
        diagnostics: Format,
        /// Run no `git`: every git package must be locked and cached
        #[arg(long)]
        offline: bool,
    },
    /// What each function takes, does and reaches, after a type check
    Facts {
        /// The program: a `.la` file, or a name from `[programs]` in `lugha.toml` [default: the first listed]
        #[arg(value_name = "PROGRAM")]
        program: Option<PathBuf>,
        /// The main file `program` names, once picked.
        #[arg(skip)]
        file: PathBuf,
        /// One JSON document, for tools
        #[arg(long)]
        json: bool,
        /// Diagnostic format
        #[arg(long, value_enum, default_value = "human")]
        diagnostics: Format,
        /// Run no `git`: every git package must be locked and cached
        #[arg(long)]
        offline: bool,
    },
    /// A package's public API: printed, written to `lugha.api`, or checked against it
    Api {
        /// The package's folder or its `lugha.toml` (default: the current folder)
        path: Option<PathBuf>,
        /// Write it to `lugha.api` beside `lugha.toml`
        #[arg(long, conflicts_with = "check")]
        write: bool,
        /// Compare it with `lugha.api`: exit 1 with the changes and the verdict when they differ
        #[arg(long)]
        check: bool,
        /// Diagnostic format
        #[arg(long, value_enum, default_value = "human")]
        diagnostics: Format,
        /// Run no `git`: every git package must be locked and cached
        #[arg(long)]
        offline: bool,
    },
    /// Fetch every git package's newest matching tag and rewrite `lugha.lock`
    Update {
        /// The program: a `.la` file, or a name from `[programs]` in `lugha.toml` [default: the first listed]
        #[arg(value_name = "PROGRAM")]
        program: Option<PathBuf>,
        /// The main file `program` names, once picked.
        #[arg(skip)]
        file: PathBuf,
        /// Diagnostic format
        #[arg(long, value_enum, default_value = "human")]
        diagnostics: Format,
    },
    /// Format .la files in place in the one canonical style
    Fmt {
        /// Files or folders (every .la file under them) [default: the current folder]
        paths: Vec<PathBuf>,
        /// Write nothing; list the files that would change and exit 1 if any
        #[arg(long)]
        check: bool,
        /// Diagnostic format
        #[arg(long, value_enum, default_value = "human")]
        diagnostics: Format,
    },
    /// Run the `@test` functions in .la files, each in its own process
    Test {
        /// Files or folders (every .la file under them) [default: the current folder]
        paths: Vec<PathBuf>,
        /// Run only the tests whose `module.name` contains TEXT (repeatable)
        #[arg(long, value_name = "TEXT")]
        filter: Vec<String>,
        /// Each --filter must equal a whole test name
        #[arg(long)]
        exact: bool,
        /// Also run the `@test(integration)` tests, given the real world
        #[arg(long)]
        integration: bool,
        /// Fail a test that runs longer than SECS seconds
        #[arg(long, value_name = "SECS", default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..))]
        timeout: u64,
        /// List the tests and where they are; build and run nothing
        #[arg(long)]
        list: bool,
        /// One JSON object per line, for tools such as editors
        #[arg(long)]
        json: bool,
        /// Diagnostic format, for compile errors on stderr
        #[arg(long, value_enum, default_value = "human")]
        diagnostics: Format,
        /// The x86-64 level the test executables are built for [default: x86-64]
        #[arg(long, value_enum)]
        cpu: Option<CpuLevel>,
        /// The platform to build for, run under qemu for another CPU [default: this machine]
        #[arg(long, value_enum)]
        target: Option<TargetArg>,
        /// Run plain tests with ready tasks picked at random from SEED (drawn if not given)
        #[arg(long, value_name = "SEED", num_args = 0..=1, require_equals = true)]
        shuffle: Option<Option<u64>>,
    },
    /// Explain an error or warning code, or list every code
    Explain {
        /// The code, such as E0501 [default: list every code]
        code: Option<String>,
    },
    /// Read the Lugha skill: how to write Lugha, for people and AI assistants
    Skill(SkillRequest),
    /// Serve the Language Server Protocol on stdin/stdout, for editors
    Lsp,
    /// Start a program (or with --lib a library) in a folder; never overwrites
    Init {
        /// The folder [default: the current one]
        folder: Option<PathBuf>,
        /// Make a library: src/<name>.la and examples/hello.la
        #[arg(long)]
        lib: bool,
        /// The package name [default: the folder's name]
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
    },
}

/// `lughac skill`'s arguments: a page, or one of the flags, or neither
/// (the overview); `--project` only beside `--install`.
#[derive(Args)]
#[group(skip)]
#[command(group(
    clap::ArgGroup::new("skill_request")
        .args(["page", "list", "search", "export", "install"])
        .multiple(false)
))]
pub(super) struct SkillRequest {
    /// A page, such as `functions` or `concepts/02-functions` [default: the overview]
    pub(super) page: Option<String>,
    /// List every page with its summary, in teaching order
    #[arg(long)]
    pub(super) list: bool,
    /// Print every line containing TEXT (any case), as page:line: text
    #[arg(long, value_name = "TEXT")]
    pub(super) search: Option<String>,
    /// Write the skill as DIR/lugha/, ready to upload as an Agent Skill
    #[arg(long, value_name = "DIR")]
    pub(super) export: Option<PathBuf>,
    /// Write the skill where Claude Code reads it: ~/.claude/skills/lugha/,
    /// replacing an older copy
    #[arg(long)]
    pub(super) install: bool,
    /// With --install: into ./.claude/skills/lugha/, for this project only
    #[arg(long, requires = "install")]
    pub(super) project: bool,
}

impl Command {
    pub(super) fn format(&self) -> Format {
        match self {
            Command::Build { options, .. } | Command::Run { options, .. } => options.diagnostics,
            Command::Check { diagnostics, .. }
            | Command::Facts { diagnostics, .. }
            | Command::Api { diagnostics, .. }
            | Command::Update { diagnostics, .. }
            | Command::Fmt { diagnostics, .. }
            | Command::Test { diagnostics, .. } => *diagnostics,
            Command::Skill(_) | Command::Init { .. } | Command::Lsp | Command::Explain { .. } => {
                Format::Human
            }
        }
    }

    /// The program the command reads, as given.
    pub(super) fn file(&self) -> Option<String> {
        match self {
            Command::Build { program, .. }
            | Command::Run { program, .. }
            | Command::Check { program, .. }
            | Command::Facts { program, .. }
            | Command::Update { program, .. } => Some(
                program
                    .as_ref()
                    .map_or("the default program".into(), |p| p.display().to_string()),
            ),
            Command::Skill(_)
            | Command::Init { .. }
            | Command::Lsp
            | Command::Fmt { .. }
            | Command::Api { .. }
            | Command::Test { .. }
            | Command::Explain { .. } => None,
        }
    }
}

#[derive(Args)]
pub(super) struct Options {
    /// Diagnostic format
    #[arg(long, value_enum, default_value = "human")]
    pub(super) diagnostics: Format,
    /// Optimisation level: 0 or 2
    #[arg(short = 'O', value_name = "LEVEL", default_value = "0", value_parser = opt_level)]
    pub(super) opt: OptLevel,
    /// The x86-64 level the executable is built for; `native` runs only on CPUs like this one
    #[arg(long, value_enum)]
    pub(super) cpu: Option<CpuLevel>,
    /// Run no `git`: every git package must be locked and cached
    #[arg(long)]
    pub(super) offline: bool,
}

impl Options {
    pub(super) fn mode(&self) -> Mode {
        offline_mode(self.offline)
    }
}

/// How a build may fetch git packages: never with `--offline`.
pub(super) fn offline_mode(offline: bool) -> Mode {
    Mode {
        offline,
        update: false,
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Format {
    Human,
    Json,
}

/// `--cpu`'s values: a fixed list, since LLVM only
/// warns about a CPU name it doesn't know and builds generic code.
#[derive(Clone, Copy, ValueEnum)]
pub(super) enum CpuLevel {
    #[value(name = "x86-64")]
    X86_64,
    #[value(name = "x86-64-v2")]
    V2,
    #[value(name = "x86-64-v3")]
    V3,
    #[value(name = "x86-64-v4")]
    V4,
    Native,
}

impl Options {
    /// `--cpu`, or the baseline when it isn't given.
    pub(super) fn cpu(&self) -> Cpu {
        self.cpu.map_or(Cpu::default(), Into::into)
    }
}

/// `$LUGHA_CALL_COSTS`: `1` simulates the per-call costs of growable stacks
/// and preemption, a measuring tool for the benchmarks. `$LUGHA_RC_CHECK`:
/// `1` builds for the owner check, which the program then runs with the
/// same variable set.
pub(super) fn instruments_from_env() -> Instruments {
    let set = |name: &str| std::env::var(name).as_deref() == Ok("1");
    Instruments {
        call_costs: set("LUGHA_CALL_COSTS"),
        rc_check: set("LUGHA_RC_CHECK"),
    }
}

impl Command {
    /// Whether this command names an ARM target and an x86-64 `--cpu`
    /// level: a usage error.
    pub(super) fn arm_with_cpu(&self) -> bool {
        // By the target's CPU, so every ARM target counts, new ones too.
        let arm = |t: &Option<TargetArg>| {
            t.is_some_and(|t| Target::from(t).arch() != crate::codegen::Arch::X86_64)
        };
        match self {
            Command::Build {
                target, options, ..
            }
            | Command::Run {
                target, options, ..
            } => arm(target) && options.cpu.is_some(),
            Command::Test { target, cpu, .. } => arm(target) && cpu.is_some(),
            _ => false,
        }
    }
}

/// `--jni-lang`'s values.
#[derive(Clone, Copy, ValueEnum)]
pub(super) enum JniLang {
    Kotlin,
    Java,
}

/// `--target`'s values.
#[derive(Clone, Copy, ValueEnum)]
pub(super) enum TargetArg {
    #[value(name = "x86_64-unknown-linux-gnu")]
    X86_64,
    #[value(name = "aarch64-unknown-linux-gnu")]
    Aarch64,
    #[value(name = "x86_64-unknown-linux-musl")]
    X86_64Musl,
    #[value(name = "aarch64-unknown-linux-musl")]
    Aarch64Musl,
    #[value(name = "aarch64-apple-darwin")]
    Aarch64MacOs,
    #[value(name = "x86_64-pc-windows-gnu")]
    X86_64Windows,
    #[value(name = "aarch64-pc-windows-gnu")]
    Aarch64Windows,
    #[value(name = "aarch64-linux-android")]
    Aarch64Android,
    #[value(name = "x86_64-linux-android")]
    X86_64Android,
    #[value(name = "armv7-linux-androideabi")]
    Armv7Android,
    #[value(name = "armv7-unknown-linux-gnueabihf")]
    Armv7,
    #[value(name = "armv7-unknown-linux-musleabihf")]
    Armv7Musl,
    #[value(name = "wasm32-unknown-unknown")]
    Wasm32,
}

impl From<TargetArg> for Target {
    fn from(target: TargetArg) -> Target {
        match target {
            TargetArg::X86_64 => Target::X86_64Linux,
            TargetArg::Aarch64 => Target::Aarch64Linux,
            TargetArg::X86_64Musl => Target::X86_64LinuxMusl,
            TargetArg::Aarch64Musl => Target::Aarch64LinuxMusl,
            TargetArg::Aarch64MacOs => Target::Aarch64MacOs,
            TargetArg::X86_64Windows => Target::X86_64Windows,
            TargetArg::Aarch64Windows => Target::Aarch64Windows,
            TargetArg::Aarch64Android => Target::Aarch64Android,
            TargetArg::X86_64Android => Target::X86_64Android,
            TargetArg::Armv7Android => Target::Armv7Android,
            TargetArg::Armv7 => Target::Armv7Linux,
            TargetArg::Armv7Musl => Target::Armv7LinuxMusl,
            TargetArg::Wasm32 => Target::Wasm32,
        }
    }
}

impl From<CpuLevel> for Cpu {
    fn from(level: CpuLevel) -> Cpu {
        match level {
            CpuLevel::X86_64 => Cpu::X86_64,
            CpuLevel::V2 => Cpu::V2,
            CpuLevel::V3 => Cpu::V3,
            CpuLevel::V4 => Cpu::V4,
            CpuLevel::Native => Cpu::Native,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Emit {
    Tokens,
    Ast,
    Ir,
}

pub(super) fn opt_level(level: &str) -> Result<OptLevel, String> {
    match level {
        "0" => Ok(OptLevel::O0),
        "2" => Ok(OptLevel::O2),
        _ => Err("expected 0 or 2".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::Parser;

    fn arm_with_cpu(args: &[&str]) -> bool {
        let cli = Cli::try_parse_from(args).expect("parses");
        cli.command.arm_with_cpu()
    }

    #[test]
    fn an_x86_level_with_any_arm_target_is_refused() {
        for target in [
            "aarch64-unknown-linux-gnu",
            "aarch64-unknown-linux-musl",
            "aarch64-apple-darwin",
            "aarch64-pc-windows-gnu",
            "aarch64-linux-android",
            "armv7-unknown-linux-gnueabihf",
            "armv7-unknown-linux-musleabihf",
            "wasm32-unknown-unknown",
        ] {
            assert!(
                arm_with_cpu(&[
                    "lughac",
                    "build",
                    "a.la",
                    "--target",
                    target,
                    "--cpu",
                    "x86-64-v3"
                ]),
                "{target}"
            );
            assert!(
                !arm_with_cpu(&["lughac", "build", "a.la", "--target", target]),
                "{target}"
            );
        }
        for target in ["x86_64-pc-windows-gnu", "x86_64-linux-android"] {
            assert!(!arm_with_cpu(&[
                "lughac",
                "build",
                "a.la",
                "--target",
                target,
                "--cpu",
                "x86-64-v3"
            ]));
        }
    }
}
