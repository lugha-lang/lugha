//! The systems a runtime is joined for, and the parts of
//! [`RUNTIME_PARTS`] each takes: every part outside `os/` is shared, and
//! each system has its own folder under `os/`.

use super::runtime_parts::{RUNTIME_PARTS, RUNTIME_SOURCE};

/// The parts of [`RUNTIME_PARTS`] only Linux has (`os/linux/`): its OS
/// layer, its CPU code, and what confines folders and locks the process
/// down with Linux's own calls. Every part outside `os/` is shared, and
/// calls the OS only through `os/layer.c`'s functions.
pub const LINUX_ONLY: [&str; 6] = [
    "os/linux/os.c",
    "os/linux/x86_64.c",
    "os/linux/aarch64.c",
    "os/linux/arm.c",
    "os/linux/dir_resolve.c",
    "os/linux/lockdown.c",
];

/// The parts of [`RUNTIME_PARTS`] only macOS has (`os/darwin/`), each
/// joined where its Linux counterpart is.
pub const DARWIN_ONLY: [&str; 5] = [
    "os/darwin/os.c",
    "os/darwin/trust.c",
    "os/darwin/aarch64.c",
    "os/darwin/dir_resolve.c",
    "os/darwin/lockdown.c",
];

/// The parts of [`RUNTIME_PARTS`] only Android has (`os/android/`): it is
/// Linux's runtime otherwise, but confines folders with the walk
/// (`os/posix/dir_walk.c`) instead of `openat2`, which an app's sandbox
/// ends a program for.
pub const ANDROID_ONLY: [&str; 1] = ["os/android/dir_resolve.c"];

/// The parts of [`RUNTIME_PARTS`] only Windows has (`os/windows/`): its
/// OS layer, its CPU code, and what fails closed until it is built.
pub const WINDOWS_ONLY: [&str; 14] = [
    "os/windows/os.c",
    "os/windows/crash.c",
    "os/windows/paths.c",
    "os/windows/trust.c",
    "os/windows/dir_resolve.c",
    "os/windows/dir.c",
    "os/windows/dir_names.c",
    "os/windows/x86_64.c",
    "os/windows/aarch64.c",
    "os/windows/net_options.c",
    "os/windows/sockets.c",
    "os/windows/command_line.c",
    "os/windows/process.c",
    "os/windows/lockdown.c",
];

/// The parts of [`RUNTIME_PARTS`] only a WebAssembly module has
/// (`os/wasm/`): an OS layer with no operating system, which takes none of
/// `os/posix/`.
pub const WASM_ONLY: [&str; 1] = ["os/wasm/os.c"];

/// The system a runtime is joined for: which parts it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Linux, glibc or musl: `os/linux/` and `os/posix/`.
    Linux,
    /// macOS: `os/darwin/` and `os/posix/`.
    MacOs,
    /// Windows: `os/windows/`, and none of `os/posix/`.
    Windows,
    /// Android: Linux's, but the folder walk for Linux's confinement.
    Android,
    /// A WebAssembly module with no host: `os/wasm/`, and none of
    /// `os/posix/`.
    Wasm,
}

impl System {
    /// The system lughac runs on: Linux, macOS on a Mac, or Windows.
    pub fn host() -> System {
        if cfg!(target_os = "macos") {
            System::MacOs
        } else if cfg!(windows) {
            System::Windows
        } else {
            System::Linux
        }
    }

    /// The system of the triple `triple`.
    pub fn of(triple: &str) -> System {
        if triple.contains("-apple-") {
            System::MacOs
        } else if triple.contains("-windows") {
            System::Windows
        } else if triple.ends_with("-android") {
            System::Android
        } else if triple.starts_with("wasm32-") {
            System::Wasm
        } else {
            System::Linux
        }
    }

    /// The parts this system leaves out, by name or folder: the other
    /// systems' own, and what it does another way.
    fn left_out(self) -> &'static [&'static str] {
        match self {
            System::Linux => &[
                "os/darwin/",
                "os/windows/",
                "os/android/",
                "os/wasm/",
                "os/posix/dir_walk.c",
            ],
            System::MacOs => &["os/linux/", "os/windows/", "os/android/", "os/wasm/"],
            System::Windows => &[
                "os/linux/",
                "os/darwin/",
                "os/android/",
                "os/wasm/",
                "os/posix/",
            ],
            System::Android => &[
                "os/darwin/",
                "os/windows/",
                "os/wasm/",
                "os/linux/dir_resolve.c",
            ],
            System::Wasm => &[
                "os/linux/",
                "os/darwin/",
                "os/windows/",
                "os/android/",
                "os/posix/",
            ],
        }
    }
}

/// The runtime joined for `system`: every part it doesn't leave out, in
/// order; [`RUNTIME_SOURCE`] for Linux.
pub fn runtime_source(system: System) -> std::borrow::Cow<'static, str> {
    if system == System::Linux {
        return std::borrow::Cow::Borrowed(RUNTIME_SOURCE);
    }
    let left_out = system.left_out();
    let parts = RUNTIME_PARTS
        .iter()
        .filter(|(name, _)| !left_out.iter().any(|out| name.starts_with(out)));
    std::borrow::Cow::Owned(parts.map(|(_, src)| *src).collect())
}

/// The parts Linux, macOS and Android share but Windows doesn't
/// (`os/posix/`), but the folder walk, which Linux doesn't take.
pub const POSIX_ONLY: [&str; 7] = [
    "os/posix/faults.c",
    "os/posix/basics.c",
    "os/posix/dir.c",
    "os/posix/dir_names.c",
    "os/posix/process.c",
    "os/posix/sockets.c",
    "os/posix/udp_options.c",
];

#[cfg(test)]
mod tests {
    use super::{ANDROID_ONLY, RUNTIME_PARTS, RUNTIME_SOURCE, System, WASM_ONLY, runtime_source};

    #[test]
    fn the_host_is_the_system_lughac_was_built_for() {
        let expected = if cfg!(target_os = "macos") {
            System::MacOs
        } else if cfg!(windows) {
            System::Windows
        } else {
            System::Linux
        };
        assert_eq!(System::host(), expected);
    }

    #[test]
    fn android_is_linux_with_the_folder_walk_for_openat2() {
        assert_eq!(System::of("aarch64-linux-android"), System::Android);
        assert_eq!(System::of("x86_64-linux-android"), System::Android);
        let android = runtime_source(System::Android);
        let part = |name: &str| {
            RUNTIME_PARTS
                .iter()
                .find(|(n, _)| *n == name)
                .expect(name)
                .1
        };
        for name in ANDROID_ONLY
            .iter()
            .chain(&["os/posix/dir_walk.c", "os/linux/os.c"])
        {
            assert!(android.contains(part(name)), "{name}");
        }
        for name in ["os/linux/dir_resolve.c", "os/darwin/dir_resolve.c"] {
            assert!(!android.contains(part(name)), "{name}");
        }
        // Linux keeps `openat2`, and never joins the walk.
        assert!(RUNTIME_SOURCE.contains(part("os/linux/dir_resolve.c")));
        assert!(!RUNTIME_SOURCE.contains(part("os/posix/dir_walk.c")));
        // macOS joins its own part, then the walk, as one file before.
        let mac = runtime_source(System::MacOs);
        let own = mac
            .find(part("os/darwin/dir_resolve.c"))
            .expect("macOS's part");
        let walk = mac.find(part("os/posix/dir_walk.c")).expect("the walk");
        assert!(own < walk);
    }

    #[test]
    fn a_wasm_module_takes_its_own_layer_and_nothing_of_posix() {
        assert_eq!(System::of("wasm32-unknown-unknown"), System::Wasm);
        let wasm = runtime_source(System::Wasm);
        let part = |name: &str| {
            RUNTIME_PARTS
                .iter()
                .find(|(n, _)| *n == name)
                .expect(name)
                .1
        };
        assert!(wasm.contains(part(WASM_ONLY[0])));
        for (name, text) in RUNTIME_PARTS {
            if name.starts_with("os/") && !WASM_ONLY.contains(&name) && name != "os/layer.c" {
                assert!(!wasm.contains(text), "{name}");
            }
        }
        // No other system takes it.
        for system in [
            System::Linux,
            System::MacOs,
            System::Windows,
            System::Android,
        ] {
            assert!(!runtime_source(system).contains(part(WASM_ONLY[0])));
        }
    }
}
