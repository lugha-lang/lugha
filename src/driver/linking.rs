//! Turning a checked program into what runs: an executable, or with
//! `--shared` a shared library and its C header, through codegen and the
//! target's C compiler.

use std::path::{Path, PathBuf};

use super::pipeline::{
    Failure, Front, checked, codegen_failure, internal, sources, temp_error, units,
};
use super::run::TempDir;
use crate::codegen::{self, Cpu, Instruments, OptLevel, Target};
use crate::diagnostic::Diagnostic;
use crate::link;
use crate::modules::Module;

/// The C name every shared library gives C to let go of a held value.
pub(super) const HELD_RELEASE: &str = "lugha_held_release";

/// The C names every shared library gives C to open a scope and close it.
pub(super) const SCOPE_OPEN: &str = "lugha_scope_open";
pub(super) const SCOPE_CLOSE: &str = "lugha_scope_close";

/// Compiles and links `front` at `opt` for `cpu` on `target` into the executable `exe`,
/// with what its `[link]` tables add: `pkg-config` runs first, so its
/// failures come before codegen's work.
pub(super) fn build(
    front: &Front,
    code: (OptLevel, Cpu, Target, Instruments),
    exe: &Path,
) -> Result<(), Failure> {
    let plan = plan(front, code.2)?;
    build_with(front, code, (exe, None), None, plan)
}

/// [`build`] with the link's `plan` already made, keeping its units'
/// objects in `units` when given (`driver::unit_cache`).
pub(super) fn build_planned(
    front: &Front,
    code: (OptLevel, Cpu, Target, Instruments),
    (exe, units): (&Path, Option<&Path>),
    plan: link::Plan,
) -> Result<(), Failure> {
    build_with(front, code, (exe, units), None, plan)
}

/// [`build`] for `--shared`: the shared library `out`, which C calls
/// through `front`'s exports, and their C header beside it, named after
/// the source file `file`.
pub(super) fn build_shared(
    front: &Front,
    code: (OptLevel, Cpu, Target, Instruments),
    (file, out): (&Path, &Path),
    jni: Option<(&str, super::jni::Lang)>,
) -> Result<(), Failure> {
    let plan = plan(front, code.2)?;
    build_shared_planned(front, code, (file, out, None), jni, plan)
}

/// [`build_shared`] with the link's `plan` already made, keeping its
/// units' objects in `units` when given.
pub(super) fn build_shared_planned(
    front: &Front,
    code: (OptLevel, Cpu, Target, Instruments),
    (file, out, units): (&Path, &Path, Option<&Path>),
    jni: Option<(&str, super::jni::Lang)>,
    plan: link::Plan,
) -> Result<(), Failure> {
    let mut symbols: Vec<String> = front
        .modules
        .iter()
        .filter_map(|m| m.program.as_ref())
        .flat_map(|p| &p.items)
        .filter_map(|item| match item {
            crate::ast::Item::Fun(f) => f
                .export
                .as_ref()
                .map(|e| e.symbol.as_ref().unwrap_or(&f.name).name.clone()),
            _ => None,
        })
        .collect();
    // How C lets go of a held value, and opens and closes a scope, in every
    // library with a host to call them.
    if !code.2.is_wasm() {
        symbols.push(HELD_RELEASE.to_string());
        symbols.push(SCOPE_OPEN.to_string());
        symbols.push(SCOPE_CLOSE.to_string());
    }
    // `--jni`: the glue Kotlin or Java calls through, and their class.
    let lib = out.file_stem().unwrap_or(out.as_os_str()).to_string_lossy();
    let lib = lib.strip_prefix("lib").unwrap_or(&lib).to_string();
    let door = match jni {
        Some((class, lang)) => Some(
            super::jni::door(&front.modules, (class, lang, &lib))
                .map_err(|errors| Failure::Program(front.source.clone(), errors))?,
        ),
        None => None,
    };
    if let Some(door) = &door {
        symbols.extend(door.symbols.iter().cloned());
    }
    build_with(
        front,
        code,
        (out, units),
        Some((symbols, door.as_ref().map(|d| d.glue.clone()))),
        plan,
    )?;
    if let Some(door) = door {
        let (path, text) = door.source;
        let path = out.with_file_name("").join(path);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text));
        written.map_err(|e| {
            internal(
                &front.source,
                format!("cannot write {}: {e}", path.display()),
            )
        })?;
    }
    let stem = file
        .file_stem()
        .unwrap_or(file.as_os_str())
        .to_string_lossy();
    let header = out.with_file_name(format!("{stem}.h"));
    let layouts = front
        .checked
        .as_ref()
        .map(|c| (code.2, &c.structs, &c.enums));
    let text = super::c_header::header(&stem, &front.modules, layouts);
    std::fs::write(&header, text).map_err(|e| {
        internal(
            &front.source,
            format!("cannot write {}: {e}", header.display()),
        )
    })
}

/// What `front`'s `[link]` tables add to its link for `target`, with
/// OpenSSL where it is used: `pkg-config` runs here, so its failures come
/// before codegen's work.
pub(super) fn plan(front: &Front, target: Target) -> Result<link::Plan, Failure> {
    let tls = std_import(&front.modules, "tls", &["tls", "http"]);
    let crypto = std_import(&front.modules, "crypto", &["crypto"]);
    let openssl = link::foreign_refusals(
        (target.triple(), target.uses_system_cc()),
        &front.links,
        (tls, crypto),
        &|name| std::env::var_os(name),
        link::lughac_dir().as_deref(),
    )
    .map_err(|refused| Failure::Program(front.source.clone(), refused))?;
    let mut plan = link::Plan::new(&front.links, &mut link::pkg_config::run)
        .map_err(|e| Failure::Program(front.source.clone(), vec![e.diagnostic()]))?;
    (plan.tls, plan.crypto, plan.openssl) = (tls, crypto, openssl);
    // The target's own library folders, for the tables' `libs`, and header
    // folders, for their `c` files: before the JNI glue joins the C files,
    // which needs neither.
    let folders = |kind, line| {
        let triple = target.triple();
        link::target_libs::find(kind, triple, &|name| std::env::var_os(name)).map_err(|bad| {
            let refused = link::target_libs::bad_folder(kind, &bad, line, triple);
            Failure::Program(front.source.clone(), vec![refused])
        })
    };
    if let Some(line) = link::Plan::libs_line(&front.links) {
        plan.search_also(folders(link::target_libs::Kind::Libs, line)?);
    }
    if let Some(line) = link::Plan::c_line(&front.links) {
        plan.include_also(&folders(link::target_libs::Kind::Include, line)?);
    }
    Ok(plan)
}

/// [`build`], or with `shared` (the C names the library shows, and any C
/// glue to compile into it) a shared library, linked as `plan` says.
fn build_with(
    front: &Front,
    (opt, cpu, target, costs): (OptLevel, Cpu, Target, Instruments),
    (exe, units): (&Path, Option<&Path>),
    shared: Option<(Vec<String>, Option<String>)>,
    mut plan: link::Plan,
) -> Result<(), Failure> {
    // `debug(x)` is for development: an optimized build is a release. Only
    // the main file's package's calls are its to remove; a dependency's
    // print nothing there.
    if opt == OptLevel::O2 {
        let own = |at: usize| {
            front.modules.iter().any(|m| {
                (m.base..=m.base + m.text.len()).contains(&at)
                    && m.package == front.modules[0].package
            })
        };
        let found: Vec<Diagnostic> = checked(front)
            .debug_calls
            .iter()
            .filter(|span| own(span.start))
            .map(|&span| debug_in_release(span))
            .collect();
        if !found.is_empty() {
            return Err(Failure::Program(front.source.clone(), found));
        }
    }
    let cc = link::compiler::Compiler::for_target(target.triple(), target.uses_system_cc())
        .map_err(|e| internal(&front.source, e.to_string()))?;
    let temp = TempDir::new().map_err(|e| internal(&front.source, temp_error(e)))?;
    if let Some((symbols, glue)) = shared {
        if let Some(glue) = glue {
            let file = temp.path.join("jni.c");
            std::fs::write(&file, glue)
                .map_err(|e| internal(&front.source, format!("cannot write the JNI glue: {e}")))?;
            plan.c_files.push(link::inputs::CFile {
                file,
                flags: Vec::new(),
                own: 0,
                span: crate::span::Span::new(0, 0),
            });
        }
        plan.shared = Some(symbols);
    }
    let program = super::pipeline::mir_program(front, costs.call_costs)?;
    // One program's slots per output file, wherever it is: two programs
    // named alike elsewhere never take turns replacing each other's.
    let out = std::path::absolute(exe).unwrap_or_else(|_| exe.to_path_buf());
    let apart = format!(
        "{}\n{}\n{}\n{cpu:?}\n{costs:?}\n{}",
        front.source.files.first().map_or("", |f| f.name.as_str()),
        out.display(),
        target.triple(),
        plan.shared.is_some(),
    );
    let slots = super::unit_cache::Slots::open(super::unit_cache::slots_dir(units, &apart));
    let shared_library = plan.shared.is_some();
    let objects = objects(
        (front, shared_library),
        &program,
        (opt, cpu, target, costs),
        (&temp.path, &slots),
    )?;
    let objects: Vec<&Path> = objects.iter().map(PathBuf::as_path).collect();
    let system = link::System::of(target.triple());
    // The runtime's and `[link]` C files' objects, compiled unless cached,
    // then the linker.
    let linked = || link::link_with(&objects, &plan, (&temp.path, cc, system), exe);
    crate::timing::stage("C and link", linked).map_err(|e| match e.diagnostic() {
        Some(d) if !target.is_native() => {
            let d = link::target_libs::missing_hint(d, target.triple());
            Failure::Program(front.source.clone(), vec![d])
        }
        Some(d) => Failure::Program(front.source.clone(), vec![d]),
        None => internal(&front.source, e.to_string()),
    })
}

/// `program`'s objects, written into `dir`: at `-O0` one per unit, built
/// on several threads (`LUGHA_JOBS`); at `-O2` one for the whole program,
/// so LLVM inlines across all of it. A shared library is built whole at
/// any level: its functions stay inside it, and a linker reading its
/// exports takes `@` in a symbol's name for a version.
fn objects(
    (front, shared_library): (&Front, bool),
    program: &crate::mir::Program,
    (opt, cpu, target, costs): (OptLevel, Cpu, Target, Instruments),
    (dir, store): (&Path, &dyn codegen::UnitStore),
) -> Result<Vec<PathBuf>, Failure> {
    let units = units(&front.modules);
    let failed = |e| codegen_failure(&front.source, e);
    if opt == OptLevel::O2 || shared_library {
        let object = dir.join("prog.o");
        let sources = sources(front);
        codegen::emit_object_from_mir(
            &units,
            checked(front),
            program,
            &sources,
            opt,
            (cpu, target, costs),
            &object,
        )
        .map_err(failed)?;
        return Ok(vec![object]);
    }
    let bases: Vec<usize> = front.modules.iter().map(|m| m.base).collect();
    // A unit's key checked against its IR: for lughac's tests, and for
    // anyone who suspects a build linked old code.
    let check = std::env::var_os("LUGHA_UNITS_CHECK").is_some_and(|v| v == "1");
    let built = codegen::emit_units_from_mir(
        (&units, checked(front)),
        program,
        (&sources(front), &bases),
        (cpu, target, costs),
        (dir, store, jobs(), check),
    )
    .map_err(failed)?;
    let made = built.objects.len() - built.reused;
    crate::timing::note(format!(
        "units           {} made, {} reused",
        made, built.reused
    ));
    Ok(built.objects)
}

/// How many units build at once: `LUGHA_JOBS` when it is a number from 1
/// up, else one per CPU.
fn jobs() -> usize {
    jobs_from(std::env::var("LUGHA_JOBS").ok().as_deref())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// `LUGHA_JOBS`'s value as a count; anything but a number from 1 up is
/// ignored.
fn jobs_from(value: Option<&str>) -> Option<usize> {
    value?.trim().parse::<usize>().ok().filter(|&n| n > 0)
}

/// E0465: a `debug(x)` call at `span` in an optimized build.
fn debug_in_release(span: crate::span::Span) -> Diagnostic {
    Diagnostic::error("E0465", "`debug` is for development builds", span)
        .with_help("remove the `debug(…)` call, or build without `-O2`")
}

/// The program's import that brings in OpenSSL's `std.<module>`:
/// `None` unless the program loads it; else the first import of the
/// program's own modules that leads there (one of `via`: `std.http` leads
/// to `std.tls`). Only such programs get that runtime part and OpenSSL.
fn std_import(modules: &[Module], module: &str, via: &[&str]) -> Option<crate::span::Span> {
    if !modules.iter().any(|m| m.path == ["std", module]) {
        return None;
    }
    modules
        .iter()
        .filter(|m| m.package.as_deref() != Some("std"))
        .filter_map(|m| m.program.as_ref())
        .flat_map(|p| &p.imports)
        .find(|i| {
            let names: Vec<&str> = i.path.iter().map(|s| s.name.as_str()).collect();
            names.len() >= 2 && names[0] == "std" && via.contains(&names[1])
        })
        .map(|i| i.span)
}

/// Where `build` writes for `target` when there is no `-o`: the file name
/// without its extension, with `.exe` for Windows, which runs only names
/// ending in it.
///
/// A file with no extension gets `.out` elsewhere, so the source is never
/// overwritten.
pub(super) fn default_output(file: &Path, target: Target) -> PathBuf {
    let stem = PathBuf::from(file.file_stem().unwrap_or(file.as_os_str()));
    if target.is_windows() {
        stem.with_extension("exe")
    } else if file.extension().is_none() {
        stem.with_extension("out")
    } else {
        stem
    }
}

/// Where `build --shared` writes for `target` when there is no `-o`: the
/// system's name for a library, `lib<stem>.so`, `lib<stem>.dylib` or
/// `<stem>.dll`; a WebAssembly module's `<stem>.wasm`.
pub(super) fn shared_output(file: &Path, target: Target) -> PathBuf {
    let stem = file
        .file_stem()
        .unwrap_or(file.as_os_str())
        .to_string_lossy();
    PathBuf::from(if target.is_windows() {
        format!("{stem}.dll")
    } else if target.is_wasm() {
        format!("{stem}.wasm")
    } else if target == Target::Aarch64MacOs {
        format!("lib{stem}.dylib")
    } else {
        format!("lib{stem}.so")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_output_never_overwrites_the_source() {
        let linux = Target::X86_64Linux;
        assert_eq!(
            default_output(Path::new("arith.la"), linux),
            PathBuf::from("arith")
        );
        assert_eq!(
            default_output(Path::new("dir/prog.la"), linux),
            PathBuf::from("prog")
        );
        assert_eq!(
            default_output(Path::new("prog"), linux),
            PathBuf::from("prog.out")
        );
    }

    #[test]
    fn a_windows_build_is_named_exe() {
        for windows in [Target::X86_64Windows, Target::Aarch64Windows] {
            assert_eq!(
                default_output(Path::new("dir/app.la"), windows),
                PathBuf::from("app.exe")
            );
            assert_eq!(
                default_output(Path::new("app"), windows),
                PathBuf::from("app.exe")
            );
        }
    }

    #[test]
    fn a_shared_library_has_its_systems_name() {
        assert_eq!(
            shared_output(Path::new("dir/words.la"), Target::X86_64Linux),
            PathBuf::from("libwords.so")
        );
        assert_eq!(
            shared_output(Path::new("words.la"), Target::Aarch64Android),
            PathBuf::from("libwords.so")
        );
        assert_eq!(
            shared_output(Path::new("words.la"), Target::Aarch64MacOs),
            PathBuf::from("libwords.dylib")
        );
        assert_eq!(
            shared_output(Path::new("dir/words.la"), Target::Wasm32),
            PathBuf::from("words.wasm")
        );
        assert_eq!(
            shared_output(Path::new("words.la"), Target::X86_64Windows),
            PathBuf::from("words.dll")
        );
    }
}
