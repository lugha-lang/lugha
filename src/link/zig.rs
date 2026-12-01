//! zig as the C compiler for foreign
//! targets: a build for any machine but the one lughac runs on compiles
//! the runtime and links with `zig cc -target <zig triple>`, since zig
//! carries a C library and a linker for every platform. zig is the one in
//! `zig/` beside lughac's own executable when there is one (the Windows
//! downloads ship it), else the one on `PATH`, run from an argument list,
//! never through a shell.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::LinkError;

/// The oldest zig lughac builds with: 0.17.0 fixed parallel builds that
/// failed at random on a fresh cache.
pub const MINIMUM: (u32, u32, u32) = (0, 17, 0);

/// Where zig's releases are, for messages.
pub const DOWNLOAD: &str = "https://ziglang.org/download";

/// zig's spelling of the LLVM triple `triple`, from a fixed table, since
/// zig names platforms its own way and has renamed parts between
/// releases; `None` for a triple lughac doesn't build for. Foreign glibc
/// builds need glibc 2.28 or newer (Debian 10, Ubuntu 20.04), the oldest
/// the runtime links against.
pub fn zig_triple(triple: &str) -> Option<&'static str> {
    match triple {
        "x86_64-unknown-linux-gnu" => Some("x86_64-linux-gnu.2.28"),
        "aarch64-unknown-linux-gnu" => Some("aarch64-linux-gnu.2.28"),
        "x86_64-unknown-linux-musl" => Some("x86_64-linux-musl"),
        "aarch64-unknown-linux-musl" => Some("aarch64-linux-musl"),
        // 2.34: the oldest glibc whose 32-bit time and file offsets can be
        // 64-bit (`_TIME_BITS=64`), so dates past 2038 work.
        "armv7-unknown-linux-gnueabihf" => Some("arm-linux-gnueabihf.2.34"),
        "armv7-unknown-linux-musleabihf" => Some("arm-linux-musleabihf"),
        // macOS 14.4, Sonoma's: `os_sync_wait_on_address` came with it.
        "aarch64-apple-darwin" => Some("aarch64-macos.14.4-none"),
        // MinGW's headers and import libraries, Windows' own C runtime (UCRT).
        "x86_64-pc-windows-gnu" => Some("x86_64-windows-gnu"),
        "aarch64-pc-windows-gnu" => Some("aarch64-windows-gnu"),
        // zig's C library for WebAssembly is wasi-libc's: only the parts
        // that need no host are linked into a module (`link_args`).
        "wasm32-unknown-unknown" => Some("wasm32-wasi"),
        _ => None,
    }
}

/// The flags every C file compiled for `triple` gets: on 32-bit ARM with
/// glibc, 64-bit times and file offsets, which glibc gives there only when
/// asked (musl always does), so dates past 2038 and files past 2 GiB work
/// as on any other target, and a package's C files agree with the runtime.
/// For WebAssembly, the C library's headers for signals, `mmap` and process
/// clocks, which it otherwise refuses (their declarations are compiled,
/// but nothing that needs a host is linked); and neither a stack protector
/// nor undefined behaviour's reports, which zig compiles C with when not
/// optimizing and whose support code reads randomness and prints, which a
/// module can't: undefined behaviour still traps.
pub fn c_flags(triple: &str) -> &'static [&'static str] {
    match triple {
        "armv7-unknown-linux-gnueabihf" => &["-D_TIME_BITS=64", "-D_FILE_OFFSET_BITS=64"],
        "wasm32-unknown-unknown" => &[
            "-D_WASI_EMULATED_MMAN",
            "-D_WASI_EMULATED_SIGNAL",
            "-D_WASI_EMULATED_PROCESS_CLOCKS",
            "-fno-stack-protector",
            "-fsanitize-trap=undefined",
        ],
        _ => &[],
    }
}

/// The bytes of a WebAssembly module's stack: 1 MiB, a power of two, so
/// the stack check finds its bottom as on any stack, with 768 KiB for
/// Lugha code past the check's reserve.
pub const WASM_STACK: u32 = 1 << 20;

/// The arguments zig's link takes beyond `cc`'s for `triple`: its
/// unwinder, since zig links none for C programs on Linux and panics
/// unwind, and `-static` for musl, whose executables need nothing
/// installed. macOS needs neither: libSystem has the unwinder, and macOS
/// has no static executables. A Windows link strips (`-s`): otherwise zig
/// writes a `.pdb` beside the `.exe` describing only its own C libraries,
/// since nothing emits debug information for Lugha code. Windows also
/// needs the import libraries of
/// `WaitOnAddress` (an API set), `ProcessPrng`, Winsock (name lookups) and
/// ntdll (folders opened relative to a handle), which MinGW doesn't link
/// by default, and those a static OpenSSL needs (gdi32, crypt32). A
/// library a program calls nothing from adds no import.
pub fn link_args(triple: &str) -> Vec<OsString> {
    if triple.contains("-apple-") {
        return Vec::new();
    }
    if triple.starts_with("wasm32-") {
        return wasm_link_args();
    }
    let mut args = vec![OsString::from("-lunwind")];
    // `-musl` and `-musleabihf`.
    if triple.contains("-musl") {
        args.push(OsString::from("-static"));
    }
    if triple.contains("-windows") {
        args.push(OsString::from("-s"));
        args.push(OsString::from("-lapi-ms-win-core-synch-l1-2-0"));
        args.push(OsString::from("-lbcryptprimitives"));
        args.push(OsString::from("-lws2_32"));
        args.push(OsString::from("-liphlpapi"));
        args.push(OsString::from("-lntdll"));
        args.push(OsString::from("-lgdi32"));
        args.push(OsString::from("-lcrypt32"));
    }
    args
}

/// A WebAssembly module's link: a reactor, zig's module with no `main`,
/// whose start files import nothing and export `_initialize` (C's
/// constructors, which a host may run first); its stack first in memory,
/// at 0, so it ends at [`WASM_STACK`] and an overflow traps rather than
/// running into data; only what its exports reach (`--gc-sections`); and
/// stripped, since nothing reads debug information for Lugha code.
fn wasm_link_args() -> Vec<OsString> {
    [
        "-mexec-model=reactor".to_string(),
        format!("-Wl,-z,stack-size={WASM_STACK}"),
        "-Wl,--gc-sections".to_string(),
        "-s".to_string(),
    ]
    .into_iter()
    .map(OsString::from)
    .collect()
}

/// The version `zig version` printed: `MAJOR.MINOR.PATCH`, with anything
/// after a `-` or `+` (a development build's) ignored; `None` for any
/// other text.
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let core = text.trim().split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u32>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The zig lughac runs: `zig/zig` (`zig.exe` on Windows) in the folder
/// holding lughac when that file is there, the version a download was
/// built and checked with; else `zig`, found on `PATH`.
pub fn program() -> PathBuf {
    program_in(super::lughac_dir().as_deref())
}

/// [`program`], beside lughac's folder `dir`.
fn program_in(dir: Option<&Path>) -> PathBuf {
    let beside = dir.map(|d| {
        d.join("zig")
            .join(format!("zig{}", std::env::consts::EXE_SUFFIX))
    });
    beside
        .filter(|zig| zig.is_file())
        .unwrap_or_else(|| PathBuf::from("zig"))
}

/// Runs `zig version` with [`program`]'s zig for a build for `target`,
/// and returns what it printed.
///
/// # Errors
///
/// [`LinkError::ZigNotFound`] when there is no `zig`,
/// [`LinkError::ZigTooOld`] when it is older than [`MINIMUM`] or says
/// something that isn't a version, [`LinkError::Io`] when it can't start.
pub fn check(target: &str) -> Result<String, LinkError> {
    check_with(&program(), target)
}

/// [`check`] with the program `zig`.
fn check_with(zig: &Path, target: &str) -> Result<String, LinkError> {
    let out = match Command::new(zig).arg("version").output() {
        Ok(out) => out,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(LinkError::ZigNotFound(target.to_string()));
        }
        Err(e) => return Err(LinkError::Io(e)),
    };
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && parse_version(&text).is_some_and(|v| v >= MINIMUM) {
        return Ok(text);
    }
    // What it said is shown, cut short: a broken `zig` could print anything.
    let found: String = text.chars().take(80).collect();
    Err(LinkError::ZigTooOld {
        zig: zig.display().to_string(),
        found,
        target: target.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::{MINIMUM, link_args, parse_version, zig_triple};

    #[test]
    fn only_32_bit_arm_glibc_asks_for_64_bit_times() {
        assert_eq!(
            super::c_flags("armv7-unknown-linux-gnueabihf"),
            ["-D_TIME_BITS=64", "-D_FILE_OFFSET_BITS=64"]
        );
        for triple in [
            "armv7-unknown-linux-musleabihf",
            "aarch64-unknown-linux-gnu",
        ] {
            assert!(super::c_flags(triple).is_empty(), "{triple}");
        }
    }

    #[test]
    fn every_target_has_its_zig_spelling() {
        let table = [
            ("x86_64-unknown-linux-gnu", "x86_64-linux-gnu.2.28"),
            ("aarch64-unknown-linux-gnu", "aarch64-linux-gnu.2.28"),
            ("x86_64-unknown-linux-musl", "x86_64-linux-musl"),
            ("aarch64-unknown-linux-musl", "aarch64-linux-musl"),
            ("armv7-unknown-linux-gnueabihf", "arm-linux-gnueabihf.2.34"),
            ("armv7-unknown-linux-musleabihf", "arm-linux-musleabihf"),
            ("aarch64-apple-darwin", "aarch64-macos.14.4-none"),
            ("x86_64-pc-windows-gnu", "x86_64-windows-gnu"),
            ("aarch64-pc-windows-gnu", "aarch64-windows-gnu"),
            ("wasm32-unknown-unknown", "wasm32-wasi"),
        ];
        for (llvm, zig) in table {
            assert_eq!(zig_triple(llvm), Some(zig), "{llvm}");
        }
        assert_eq!(zig_triple("aarch64-pc-windows-gnullvm"), None);
    }

    #[test]
    fn musl_links_statically_and_every_zig_link_has_an_unwinder() {
        let strings = |t| -> Vec<String> {
            link_args(t)
                .into_iter()
                .map(|a| a.into_string().unwrap())
                .collect()
        };
        assert_eq!(
            strings("x86_64-unknown-linux-musl"),
            ["-lunwind", "-static"]
        );
        assert_eq!(strings("aarch64-unknown-linux-gnu"), ["-lunwind"]);
        assert!(
            strings("aarch64-apple-darwin").is_empty(),
            "libSystem unwinds"
        );
        assert_eq!(
            strings("x86_64-pc-windows-gnu"),
            [
                "-lunwind",
                "-s",
                "-lapi-ms-win-core-synch-l1-2-0",
                "-lbcryptprimitives",
                "-lws2_32",
                "-liphlpapi",
                "-lntdll",
                "-lgdi32",
                "-lcrypt32"
            ]
        );
        assert_eq!(
            strings("aarch64-pc-windows-gnu"),
            strings("x86_64-pc-windows-gnu"),
            "the same import libraries on either CPU"
        );
        for other in [
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-musl",
            "aarch64-apple-darwin",
        ] {
            assert!(!strings(other).contains(&"-s".to_string()), "{other}");
        }
    }

    #[test]
    fn a_wasm_module_links_as_a_stripped_reactor() {
        let args: Vec<String> = link_args("wasm32-unknown-unknown")
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        assert_eq!(
            args,
            [
                "-mexec-model=reactor",
                "-Wl,-z,stack-size=1048576",
                "-Wl,--gc-sections",
                "-s"
            ]
        );
        assert!(super::WASM_STACK.is_power_of_two());
        assert!(super::c_flags("wasm32-unknown-unknown").contains(&"-fno-stack-protector"));
    }

    #[test]
    fn versions_parse_with_development_suffixes() {
        assert_eq!(parse_version("0.17.0\n"), Some((0, 17, 0)));
        assert_eq!(parse_version("0.17.1"), Some((0, 17, 1)));
        assert_eq!(parse_version("0.18.0-dev.123+abc"), Some((0, 18, 0)));
        assert!(parse_version("0.16.0").unwrap() < MINIMUM);
        for bad in ["", "garbage", "0.17", "0.17.0.1", "v0.17.0", "0.x.0"] {
            assert_eq!(parse_version(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_zig_beside_lughac_is_chosen_when_it_is_there() {
        let dir = std::env::temp_dir().join(format!("lugha-zig-beside-{}", std::process::id()));
        let zig = dir
            .join("zig")
            .join(format!("zig{}", std::env::consts::EXE_SUFFIX));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            super::program_in(Some(&dir)),
            std::path::PathBuf::from("zig")
        );
        assert_eq!(super::program_in(None), std::path::PathBuf::from("zig"));
        std::fs::create_dir_all(zig.parent().unwrap()).unwrap();
        std::fs::write(&zig, "").unwrap();
        assert_eq!(super::program_in(Some(&dir)), zig);
        // Best effort: a leftover temp folder is harmless.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_zig_is_named_with_the_target() {
        let missing = std::path::Path::new("/nonexistent/zig");
        let err = super::check_with(missing, "x86_64-unknown-linux-musl").unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("x86_64-unknown-linux-musl") && text.contains("zig 0.17.0"),
            "{text}"
        );
        assert!(text.contains("$LUGHA_CC"), "{text}");
    }
}
