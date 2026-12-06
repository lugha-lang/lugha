//! What a link reads beyond the program's own sources, as fingerprints a
//! build can compare with its last one's: the C compiler, each `[link]` C
//! file's cached object, and the link's arguments.

use std::path::Path;

use super::compiler::Compiler;
use super::inputs::Plan;
use super::object_cache::{Cache, fnv1a};
use super::systems::System;

/// Whether objects for `system` are compiled position-independent, as a
/// shared library may hold them: not Windows' code, nor a WebAssembly
/// module's, which would import its memory's layout.
pub(super) fn pic(system: System) -> bool {
    !matches!(system, System::Windows | System::Wasm)
}

/// Each input of linking `plan` with `cc` for `system`, named, with its
/// fingerprint; `None` when a `[link]` C file has no fresh object in the
/// cache, so the link would compile it.
pub fn prints(plan: &Plan, cc: Compiler, system: System) -> Option<Vec<(String, u64)>> {
    let cache = Cache::open(cc);
    let mut prints = vec![("compiler".to_string(), fnv1a(cache.compiler().as_bytes()))];
    for c in &plan.c_files {
        let source = std::fs::read(&c.file).ok()?;
        let object = cache.cached("c", &source, &super::c_files::flags(c, pic(system)))?;
        prints.push((format!("c {}", shown(&c.file)), object));
    }
    let mut args = Vec::new();
    for arg in plan.link_args() {
        args.extend_from_slice(arg.as_encoded_bytes());
        args.push(0);
    }
    if let Some(folder) = &plan.openssl {
        args.extend_from_slice(folder.path().as_os_str().as_encoded_bytes());
    }
    prints.push(("link".to_string(), fnv1a(&args)));
    Some(prints)
}

/// `path` as a fingerprint's line names it: `/`-separated.
fn shown(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
