//! The values `lughac`'s options take, as clap reads them, and what each
//! means to the compiler: formats, CPU levels, targets, emitted stages.

use clap::ValueEnum;

use crate::codegen::{Cpu, OptLevel, Target};

/// `--diagnostics`' values.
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

/// `--via`'s values: the route a build takes to LLVM.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(super) enum Via {
    /// From the syntax tree: the old route, kept for one release.
    Ast,
    /// From the mid-level IR: every build's way.
    Mir,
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

/// `--emit`'s values: the stage to print instead of building.
#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Emit {
    Tokens,
    Ast,
    Ir,
    /// Experimental: the mid-level IR, for the programs it lowers so far.
    Mir,
}

/// `-O`'s value: `0` or `2`.
pub(super) fn opt_level(level: &str) -> Result<OptLevel, String> {
    match level {
        "0" => Ok(OptLevel::O0),
        "2" => Ok(OptLevel::O2),
        _ => Err("expected 0 or 2".to_string()),
    }
}
