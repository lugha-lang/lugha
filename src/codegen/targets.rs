//! The platforms lughac builds for.

/// A platform an executable is built for: `--target`'s values. They
/// differ in instructions, in the size of a pointer
/// ([`Target::pointer_bytes`]), in the runtime's stack switch and in how C
/// passes structs (by CPU and system), and in the C library the runtime is
/// linked with. Integers and floats have the same sizes on all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Target {
    /// x86-64 Linux with glibc, `x86_64-unknown-linux-gnu`.
    #[default]
    X86_64Linux,
    /// ARM64 Linux with glibc, `aarch64-unknown-linux-gnu`.
    Aarch64Linux,
    /// x86-64 Linux with musl, `x86_64-unknown-linux-musl`: static executables.
    X86_64LinuxMusl,
    /// ARM64 Linux with musl, `aarch64-unknown-linux-musl`: static executables.
    Aarch64LinuxMusl,
    /// macOS on Apple Silicon, `aarch64-apple-darwin`: Mach-O executables,
    /// built on Linux and run on a Mac.
    Aarch64MacOs,
    /// Windows on x86-64, `x86_64-pc-windows-gnu`: PE executables linked
    /// against Windows' own C runtime, built on Linux and run on Windows.
    X86_64Windows,
    /// Windows on ARM64, `aarch64-pc-windows-gnu`: the same, for ARM64 PCs.
    Aarch64Windows,
    /// Android on ARM64, `aarch64-linux-android`: PIE executables linked
    /// against Android's own C library (bionic) by the NDK, for Android 10
    /// and newer, built on Linux and run from a shell on the device.
    Aarch64Android,
    /// Android on x86-64, `x86_64-linux-android`: the same, for the
    /// emulator and x86-64 devices.
    X86_64Android,
    /// Android on 32-bit ARM, `armv7-linux-androideabi` (Android's
    /// `armeabi-v7a`): the same, for phones whose system is 32-bit only;
    /// C's floats go in core registers there.
    Armv7Android,
    /// 32-bit ARM Linux with glibc, `armv7-unknown-linux-gnueabihf`:
    /// ARMv7-A with hard float (Debian's armhf, Raspberry Pi OS 32-bit).
    Armv7Linux,
    /// 32-bit ARM Linux with musl, `armv7-unknown-linux-musleabihf`:
    /// static executables.
    Armv7LinuxMusl,
    /// WebAssembly with 32-bit memory and no host, `wasm32-unknown-unknown`:
    /// a module of exported functions, which imports nothing, for a host
    /// that gives it nothing (`build --shared` only).
    Wasm32,
}

/// A target's processor family: what codegen's instructions, registers and
/// C calling rules follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    /// x86-64, System V calling rules.
    X86_64,
    /// ARM64 (ARMv8-A), AAPCS64 calling rules.
    Aarch64,
    /// 32-bit ARM (ARMv7-A, hard float), AAPCS calling rules with
    /// floating-point arguments in VFP registers.
    Arm,
    /// WebAssembly with 32-bit memory: clang's C rules, a struct of one
    /// scalar passed as it, any other through memory.
    Wasm32,
}

impl Target {
    /// Every target lughac builds for.
    pub const ALL: [Target; 13] = [
        Target::X86_64Linux,
        Target::Aarch64Linux,
        Target::X86_64LinuxMusl,
        Target::Aarch64LinuxMusl,
        Target::Aarch64MacOs,
        Target::X86_64Windows,
        Target::Aarch64Windows,
        Target::Aarch64Android,
        Target::X86_64Android,
        Target::Armv7Android,
        Target::Armv7Linux,
        Target::Armv7LinuxMusl,
        Target::Wasm32,
    ];

    /// The target's LLVM triple.
    pub fn triple(self) -> &'static str {
        match self {
            Target::X86_64Linux => "x86_64-unknown-linux-gnu",
            Target::Aarch64Linux => "aarch64-unknown-linux-gnu",
            Target::X86_64LinuxMusl => "x86_64-unknown-linux-musl",
            Target::Aarch64LinuxMusl => "aarch64-unknown-linux-musl",
            Target::Aarch64MacOs => "aarch64-apple-darwin",
            Target::X86_64Windows => "x86_64-pc-windows-gnu",
            Target::Aarch64Windows => "aarch64-pc-windows-gnu",
            Target::Aarch64Android => "aarch64-linux-android",
            Target::X86_64Android => "x86_64-linux-android",
            Target::Armv7Android => "armv7-linux-androideabi",
            Target::Armv7Linux => "armv7-unknown-linux-gnueabihf",
            Target::Armv7LinuxMusl => "armv7-unknown-linux-musleabihf",
            Target::Wasm32 => "wasm32-unknown-unknown",
        }
    }

    /// The triple LLVM generates code for: [`Target::triple`], but for
    /// Android, whose carries the oldest Android supported (10, API 29),
    /// so thread-locals are the system's own rather than emulated, and for
    /// macOS, whose names the oldest macOS supported (14.4), so the object
    /// tells the linker its platform.
    pub fn llvm_triple(self) -> &'static str {
        match self {
            Target::Aarch64MacOs => "arm64-apple-macosx14.4.0",
            Target::Aarch64Android => "aarch64-unknown-linux-android29",
            Target::X86_64Android => "x86_64-unknown-linux-android29",
            Target::Armv7Android => "armv7a-unknown-linux-android29",
            other => other.triple(),
        }
    }

    /// The target's processor family.
    pub fn arch(self) -> Arch {
        match self {
            Target::X86_64Linux
            | Target::X86_64LinuxMusl
            | Target::X86_64Windows
            | Target::X86_64Android => Arch::X86_64,
            Target::Aarch64Linux
            | Target::Aarch64LinuxMusl
            | Target::Aarch64MacOs
            | Target::Aarch64Windows
            | Target::Aarch64Android => Arch::Aarch64,
            Target::Armv7Linux | Target::Armv7LinuxMusl | Target::Armv7Android => Arch::Arm,
            Target::Wasm32 => Arch::Wasm32,
        }
    }

    /// The bytes a pointer takes: 4 on a 32-bit target, else 8. Every
    /// layout codegen works out itself, and the C structs the runtime
    /// shares with generated code, follow it.
    pub fn pointer_bytes(self) -> u64 {
        match self.arch() {
            Arch::Arm | Arch::Wasm32 => 4,
            Arch::X86_64 | Arch::Aarch64 => 8,
        }
    }

    /// The bytes C's `long` takes: 4 on a 32-bit target and on Windows
    /// (whose `long` stays 32 bits on 64-bit machines), else 8.
    pub fn c_long_bytes(self) -> u8 {
        if self.pointer_bytes() == 4 || self.is_windows() {
            4
        } else {
            8
        }
    }

    /// The machine lughac itself was built for, which its own builds and
    /// runs target unless `--target` names another.
    pub fn native() -> Target {
        // lughac on a Mac: Apple Silicon's, the one Mac target.
        if cfg!(target_os = "macos") {
            return Target::Aarch64MacOs;
        }
        let arm = cfg!(target_arch = "aarch64");
        // lughac on Windows: that CPU's MinGW build, whatever C runtime
        // lughac itself was built with.
        if cfg!(windows) {
            return if arm {
                Target::Aarch64Windows
            } else {
                Target::X86_64Windows
            };
        }
        match (arm, cfg!(target_env = "musl")) {
            (false, false) => Target::X86_64Linux,
            (true, false) => Target::Aarch64Linux,
            (false, true) => Target::X86_64LinuxMusl,
            (true, true) => Target::Aarch64LinuxMusl,
        }
    }

    /// Whether this is a Windows target: `.exe` names, SEH unwinding, and
    /// Windows' own rules for passing structs to C.
    pub fn is_windows(self) -> bool {
        matches!(self, Target::X86_64Windows | Target::Aarch64Windows)
    }

    /// Whether this is an Android target: built with the NDK, run only on
    /// Android.
    pub fn is_android(self) -> bool {
        matches!(
            self,
            Target::Aarch64Android | Target::X86_64Android | Target::Armv7Android
        )
    }

    /// Whether this is WebAssembly: a module, never an executable, with no
    /// tasks, no unwinding and nothing of the operating system's.
    pub fn is_wasm(self) -> bool {
        self == Target::Wasm32
    }

    /// Whether this is the machine lughac runs on, which `run` and `test`
    /// start directly.
    pub fn is_native(self) -> bool {
        self == Target::native()
    }

    /// Whether this machine's own `cc` (and OpenSSL) builds for this
    /// target: the native target, but not Windows', which has no `cc` and
    /// is built through zig as on any other machine.
    pub fn uses_system_cc(self) -> bool {
        self.is_native() && !self.is_windows()
    }
}

#[cfg(test)]
mod tests {
    use super::{Arch, Target};

    #[test]
    fn each_target_has_its_triple_and_family() {
        let all = [
            (
                Target::X86_64Linux,
                "x86_64-unknown-linux-gnu",
                Arch::X86_64,
            ),
            (
                Target::Aarch64Linux,
                "aarch64-unknown-linux-gnu",
                Arch::Aarch64,
            ),
            (
                Target::X86_64LinuxMusl,
                "x86_64-unknown-linux-musl",
                Arch::X86_64,
            ),
            (
                Target::Aarch64LinuxMusl,
                "aarch64-unknown-linux-musl",
                Arch::Aarch64,
            ),
            (Target::Aarch64MacOs, "aarch64-apple-darwin", Arch::Aarch64),
            (Target::X86_64Windows, "x86_64-pc-windows-gnu", Arch::X86_64),
            (
                Target::Aarch64Windows,
                "aarch64-pc-windows-gnu",
                Arch::Aarch64,
            ),
            (
                Target::Aarch64Android,
                "aarch64-linux-android",
                Arch::Aarch64,
            ),
            (Target::X86_64Android, "x86_64-linux-android", Arch::X86_64),
            (Target::Armv7Android, "armv7-linux-androideabi", Arch::Arm),
            (
                Target::Armv7Linux,
                "armv7-unknown-linux-gnueabihf",
                Arch::Arm,
            ),
            (
                Target::Armv7LinuxMusl,
                "armv7-unknown-linux-musleabihf",
                Arch::Arm,
            ),
            (Target::Wasm32, "wasm32-unknown-unknown", Arch::Wasm32),
        ];
        for (target, triple, arch) in all {
            assert_eq!((target.triple(), target.arch()), (triple, arch));
        }
    }

    #[test]
    fn only_32_bit_arm_and_wasm32_have_4_byte_pointers() {
        for target in [
            Target::Armv7Linux,
            Target::Armv7LinuxMusl,
            Target::Armv7Android,
            Target::Wasm32,
        ] {
            assert_eq!(target.pointer_bytes(), 4);
            assert!(!target.is_native() && !target.is_windows());
        }
        assert!(Target::Wasm32.is_wasm() && !Target::Armv7Linux.is_wasm());
        for target in [
            Target::X86_64Linux,
            Target::Aarch64Linux,
            Target::X86_64Windows,
        ] {
            assert_eq!(target.pointer_bytes(), 8);
        }
    }

    #[test]
    fn c_long_is_4_bytes_on_32_bit_targets_and_windows() {
        for target in [
            Target::Armv7Linux,
            Target::Armv7LinuxMusl,
            Target::Wasm32,
            Target::X86_64Windows,
            Target::Aarch64Windows,
        ] {
            assert_eq!(target.c_long_bytes(), 4, "{target:?}");
        }
        for target in [
            Target::X86_64Linux,
            Target::Aarch64LinuxMusl,
            Target::Aarch64MacOs,
            Target::Aarch64Android,
        ] {
            assert_eq!(target.c_long_bytes(), 8, "{target:?}");
        }
    }

    #[test]
    fn android_is_its_own_system_and_llvm_gets_its_api_level() {
        for (target, llvm) in [
            (Target::Aarch64Android, "aarch64-unknown-linux-android29"),
            (Target::X86_64Android, "x86_64-unknown-linux-android29"),
            (Target::Armv7Android, "armv7a-unknown-linux-android29"),
        ] {
            assert!(target.is_android() && !target.is_windows() && !target.is_native());
            assert_eq!(target.llvm_triple(), llvm);
        }
        assert!(!Target::Aarch64LinuxMusl.is_android());
        assert_eq!(Target::X86_64Windows.llvm_triple(), "x86_64-pc-windows-gnu");
    }

    #[test]
    fn a_mac_object_names_the_oldest_macos_it_runs_on() {
        assert_eq!(
            Target::Aarch64MacOs.llvm_triple(),
            "arm64-apple-macosx14.4.0"
        );
        assert_eq!(Target::Aarch64MacOs.triple(), "aarch64-apple-darwin");
    }

    #[test]
    fn windows_builds_never_use_the_system_cc() {
        for target in [Target::X86_64Windows, Target::Aarch64Windows] {
            assert!(!target.uses_system_cc());
        }
        let native = Target::native();
        assert_eq!(native.uses_system_cc(), !cfg!(windows));
        assert_eq!(native.is_windows(), cfg!(windows));
    }

    #[test]
    fn only_the_build_machine_is_native() {
        let native = [
            Target::X86_64Linux,
            Target::Aarch64Linux,
            Target::X86_64LinuxMusl,
            Target::Aarch64LinuxMusl,
            Target::Aarch64MacOs,
            Target::X86_64Windows,
            Target::Aarch64Windows,
            Target::Aarch64Android,
            Target::X86_64Android,
            Target::Armv7Linux,
            Target::Armv7LinuxMusl,
            Target::Armv7Android,
        ]
        .into_iter()
        .filter(|t| t.is_native())
        .collect::<Vec<_>>();
        assert_eq!(native, vec![Target::native()]);
        // These tests run on the machine they were built for.
        let arch = if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else {
            Arch::X86_64
        };
        assert_eq!(Target::native().arch(), arch);
    }
}
