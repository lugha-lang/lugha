//! Driver — the `lughac` command line.
//!
//! Parses arguments, runs the pipeline for `build`, `run` and `check`, prints
//! the bundled spec for `spec`, starts a project for `init` and serves the
//! language server for `lsp`, prints
//! diagnostics (human or JSON) and chooses the exit code: 0 success, 1 the
//! program has errors, 2 bad usage or an internal error.

mod api;
mod api_abi;
mod api_diff;
mod build;
mod c_header;
mod c_header_asserts;
mod cli;
mod cli_values;
mod diff;
mod diff_compare;
mod diff_identity;
mod diff_render;
mod emulate;
mod explain;
mod facts;
mod fmt;
mod freshness;
mod given;
mod guard;
mod init;
mod jni;
mod jni_glue;
mod jni_source;
mod json;
mod linking;
mod lsp;
mod mir_run;
mod pipeline;
mod programs;
mod render;
mod run;
mod skill;
mod skill_install;
mod source;
mod stdout;
mod target_dir;
mod test;
mod test_build;
mod test_cycles;
mod test_json;
mod test_report;
mod update;

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

use clap::Parser;

use self::cli::{Cli, Command, Emit, Format, offline_mode};
pub use self::mir_run::{
    FromMir, Interpreted, build_from_mir, interpret, interpret_counting, interpret_with,
};
use self::pipeline::Failure;
use self::render::Report;
use self::source::Source;
use crate::codegen::{Cpu, Target};
use crate::diagnostic::Diagnostic;

/// Why `--via=mir` refuses a package's program: its builds go into
/// `target/`, whose fingerprints don't record the route.
const MIR_IN_PACKAGE: &str = "`--via=mir` builds lone files only: a package's program builds into `target/`; give `-o` to build it elsewhere";

/// Runs `lughac` with the process's arguments and standard streams.
pub fn main() -> ExitCode {
    guard::install_hook();
    let args: Vec<OsString> = std::env::args_os().collect();
    // Where to report a crash: the format and file the command asked for.
    let (format, file) = match Cli::try_parse_from(&args) {
        Ok(cli) => (cli.command.format(), cli.command.file()),
        Err(_) => (Format::Human, None),
    };
    let code = guard::guarded(format, file.as_deref(), &mut std::io::stderr(), || {
        run(args, &mut std::io::stdout(), &mut std::io::stderr())
    });
    ExitCode::from(code)
}

/// Runs `lughac` with `args` (including the program name), returning the exit code.
///
/// `lughac run` lets the compiled program inherit the process's real
/// standard streams; everything lughac itself prints goes to `stdout` and
/// `stderr`. A command that succeeds but can't write its output to `stdout` exits 2, so
/// `lughac build --emit=ir > out.ll` on a full disk isn't taken for a success; a reader that
/// stops early (`lughac skill | head`) is not a failure.
pub fn run<I, T>(args: I, stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let mut watched = stdout::Watched::new(stdout);
    let code = dispatch(args, &mut watched, stderr);
    match watched.finish() {
        Some(error) if code == 0 => {
            // Nowhere better to report it; if stderr fails too, the exit code still says so.
            let _ = writeln!(stderr, "error: cannot write the output: {error}");
            2
        }
        _ => code,
    }
}

/// Parses `args` and runs the command they name, returning its exit code.
fn dispatch<I, T>(args: I, stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            // `--help` and `--version` go to stdout with exit 0; usage errors to stderr with exit 2.
            // A failed write to stdout is kept by `run`.
            let out: &mut dyn Write = if error.use_stderr() { stderr } else { stdout };
            let _ = write!(out, "{}", error.render());
            return u8::try_from(error.exit_code()).unwrap_or(2);
        }
    };
    // `--cpu` names x86-64 levels only: a usage error, as clap's are.
    if cli.command.arm_with_cpu() {
        let message = "`--cpu` takes x86-64 levels; ARM builds for the baseline ARMv8-A (64-bit) or ARMv7-A (32-bit), WebAssembly for what every engine runs";
        let error = <Cli as clap::CommandFactory>::command()
            .error(clap::error::ErrorKind::ArgumentConflict, message);
        // Nowhere better to report it; if stderr fails too, the exit code still says so.
        let _ = write!(stderr, "{}", error.render());
        return 2;
    }
    let mut cli = cli;
    let refused = match programs::settle(&mut cli.command) {
        Ok(()) => None,
        Err(programs::Refusal::Program(failure)) => Some(failure),
        Err(programs::Refusal::Usage(message)) => {
            let error = <Cli as clap::CommandFactory>::command()
                .error(clap::error::ErrorKind::MissingRequiredArgument, message);
            // Nowhere better to report it; the exit code still says so.
            let _ = write!(stderr, "{}", error.render());
            return 2;
        }
    };
    let format = cli.command.format();
    let mut out = Output {
        stdout,
        stderr,
        format,
    };
    let result = match refused {
        Some(failure) => Err(failure),
        None => match &cli.command {
            Command::Build {
                program,
                file,
                output,
                emit,
                target,
                shared,
                jni,
                jni_lang,
                options,
                ..
            } => {
                let target = target.map_or(Target::native(), Into::into);
                // A musl build is static: there is no shared library to make.
                // A WebAssembly module is a library: there is no executable.
                let refused = if *shared && target.triple().ends_with("-musl") {
                    Some("`--shared` needs a target with shared libraries: musl builds are static")
                } else if !*shared && emit.is_none() && target.is_wasm() {
                    Some(
                        "a build for wasm32-unknown-unknown makes a module of the functions its host calls: add `--shared`",
                    )
                } else if jni.is_some() && target.is_wasm() {
                    Some("`--jni` makes a library Java loads, which a WebAssembly module isn't")
                } else if options.via == cli::Via::Mir
                    && matches!(emit, Some(Emit::Tokens | Emit::Ast | Emit::Mir))
                {
                    Some(
                        "`--via=mir` builds a program or prints its IR: not with `--emit=tokens|ast|mir`",
                    )
                } else {
                    None
                };
                if let Some(message) = refused {
                    let error = <Cli as clap::CommandFactory>::command()
                        .error(clap::error::ErrorKind::ArgumentConflict, message);
                    // Nowhere better to report it; the exit code still says so.
                    let _ = write!(out.stderr, "{}", error.render());
                    return 2;
                }
                let code = (options.opt, options.cpu(), target, options.instruments());
                // A class Java can hold, `com.example.Words`.
                if let Some(class) = jni.as_deref().filter(|c| !jni::valid_class(c)) {
                    let message = format!(
                        "`--jni {class}` needs a class name Java can hold: identifiers joined by `.`, as `com.example.Words`"
                    );
                    let error = <Cli as clap::CommandFactory>::command()
                        .error(clap::error::ErrorKind::InvalidValue, message);
                    // Nowhere better to report it; the exit code still says so.
                    let _ = write!(out.stderr, "{}", error.render());
                    return 2;
                }
                let lang = match jni_lang {
                    Some(cli::JniLang::Java) => jni::Lang::Java,
                    _ => jni::Lang::Kotlin,
                };
                // Without `-o`, a package's build goes into its target folder.
                let place = match (output, emit) {
                    (None, None) => target_dir::place(
                        (file, program.as_deref()),
                        (options.opt, target),
                        *shared,
                    ),
                    _ => None,
                };
                if options.via == cli::Via::Mir && place.is_some() {
                    out.error(MIR_IN_PACKAGE);
                    return 2;
                }
                build::build(
                    &mut out,
                    (file, *shared, jni.as_deref().map(|c| (c, lang))),
                    (output.as_deref(), place),
                    *emit,
                    (code, options.mode()),
                )
            }
            Command::Run {
                program,
                file,
                target,
                options,
                args,
                ..
            } => {
                let target = target.map_or(Target::native(), Into::into);
                // Before building: a missing emulator is found in a moment.
                match emulate::runner(target) {
                    Err(message) => {
                        out.error(&message);
                        Ok(2)
                    }
                    Ok(runner) => pipeline::front(file, options.mode()).and_then(|front| {
                        out.diagnostics(&front.source, &front.warnings);
                        let code = (options.opt, options.cpu(), target, options.instruments());
                        let place = target_dir::place(
                            (file, program.as_deref()),
                            (options.opt, target),
                            false,
                        )
                        .map(|out| (file.as_path(), out));
                        if options.via == cli::Via::Mir && place.is_some() {
                            out.error(MIR_IN_PACKAGE);
                            return Ok(2);
                        }
                        run::run(&front, code, &runner, args, place)
                    }),
                }
            }
            Command::Check { file, offline, .. } => {
                pipeline::front_check(file, offline_mode(*offline)).map(|front| {
                    out.diagnostics(&front.source, &front.warnings);
                    0
                })
            }
            Command::Facts {
                file,
                json,
                offline,
                ..
            } => pipeline::facts(file, offline_mode(*offline)).map(|(source, facts, warnings)| {
                out.diagnostics(&source, &warnings);
                out.print(&facts::render(&facts, &source, *json));
                0
            }),
            Command::Api {
                path,
                write,
                check,
                offline,
                ..
            } => {
                let action = match (write, check) {
                    (true, _) => api::Action::Write,
                    (_, true) => api::Action::Check,
                    _ => api::Action::Print,
                };
                api::api(path.as_deref(), action, offline_mode(*offline), &mut out)
            }
            Command::Diff {
                old,
                new,
                json,
                offline,
                ..
            } => diff::diff(old, new.as_deref(), *json, offline_mode(*offline), &mut out),
            Command::Update { file, .. } => {
                update::update(file).map(|(source, warnings, notes)| {
                    out.diagnostics(&source, &warnings);
                    for note in notes {
                        out.print(&note);
                    }
                    0
                })
            }
            Command::Fmt { paths, check, .. } => Ok(fmt::fmt(paths, *check, &mut out)),
            Command::Test {
                paths,
                filter,
                exact,
                integration,
                timeout,
                list,
                json,
                cpu,
                target,
                shuffle,
                via,
                ..
            } => Ok(test::test(
                &test::Request {
                    paths,
                    filters: filter,
                    exact: *exact,
                    integration: *integration,
                    timeout: std::time::Duration::from_secs(*timeout),
                    list: *list,
                    json: *json,
                    cpu: cpu.map_or(Cpu::default(), Into::into),
                    target: target.map_or(Target::native(), Into::into),
                    shuffle: shuffle.map(|seed| seed.unwrap_or_else(test::draw_seed)),
                    instruments: crate::codegen::Instruments {
                        mir: *via == cli::Via::Mir,
                        ..cli::instruments_from_env()
                    },
                },
                &mut out,
            )),
            Command::Explain { code } => Ok(explain::run(code.as_deref(), out.stdout, out.stderr)),
            Command::Skill(request) => Ok(skill::run(request, out.stdout, out.stderr)),
            Command::Lsp => Ok(lsp::serve(out.stderr)),
            Command::Init { folder, lib, name } => Ok(init::init(
                &init::Request {
                    folder: folder.as_deref(),
                    lib: *lib,
                    name: name.as_deref(),
                },
                out.stdout,
                out.stderr,
            )),
        },
    };
    match result {
        Ok(code) => code,
        Err(Failure::Program(source, diagnostics)) => {
            out.diagnostics(&source, &diagnostics);
            1
        }
        Err(Failure::Internal(source, report)) => {
            out.report(&source, &report);
            2
        }
    }
}

/// Where lughac's own output goes. Write errors are ignored here: `stdout::Watched` keeps
/// the one that matters, and `run` turns it into the exit code.
struct Output<'a> {
    stdout: &'a mut dyn Write,
    stderr: &'a mut dyn Write,
    format: Format,
}

impl Output<'_> {
    fn print(&mut self, text: &str) {
        let _ = self.stdout.write_all(text.as_bytes());
    }

    /// A line about what lughac did, for people: not in the JSON format.
    fn note(&mut self, message: &str) {
        if matches!(self.format, Format::Human) {
            let _ = writeln!(self.stderr, "{message}");
        }
    }

    /// One of lughac's own errors, not tied to a source.
    fn error(&mut self, message: &str) {
        let _ = writeln!(self.stderr, "error: {message}");
    }

    fn diagnostics(&mut self, source: &Source, diagnostics: &[Diagnostic]) {
        for diagnostic in diagnostics {
            self.report(source, &Report::from(diagnostic));
        }
        // People read the human format; tools read JSON, which has the codes.
        if matches!(self.format, Format::Human)
            && let Some(hint) = explain::hint(diagnostics)
        {
            let _ = self.stderr.write_all(hint.as_bytes());
        }
    }

    fn report(&mut self, source: &Source, report: &Report) {
        let text = match self.format {
            Format::Human => render::human(report, source),
            Format::Json => json::line(report, source),
        };
        let _ = self.stderr.write_all(text.as_bytes());
    }
}
