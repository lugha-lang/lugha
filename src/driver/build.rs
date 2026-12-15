//! The `build` command: compiling to an executable, or printing a stage
//! with `--emit=tokens|ast|ir|mir`, for every module.

use std::path::{Path, PathBuf};

use super::pipeline::{self, Failure, Front};
use super::source::line_col;
use super::{Emit, Output};
use crate::codegen::{Cpu, Instruments, OptLevel, Target};
use crate::modules::fetch::Mode;
use crate::parser::sexp;

pub(super) fn build(
    out: &mut Output,
    (file, shared, jni): (&Path, bool, Option<(&str, super::jni::Lang)>),
    (output, place): (Option<&Path>, Option<PathBuf>),
    emit: Option<Emit>,
    (code, mode): ((OptLevel, Cpu, Target, Instruments), Mode),
) -> Result<u8, Failure> {
    if let Some(Emit::Tokens) = emit {
        return tokens(out, file, mode);
    }
    // `--emit=ast` shows the tree even when it doesn't type-check.
    let front: Front = if let Some(Emit::Ast) = emit {
        pipeline::parsed(file, mode)?
    } else if shared {
        pipeline::front_shared(file, mode, code.2.is_wasm())?
    } else {
        pipeline::front(file, mode)?
    };
    out.diagnostics(&front.source, &front.warnings);
    match emit {
        Some(Emit::Ast) => {
            for module in &front.modules {
                out.print(&header(&front.modules, &module.path));
                let program = module.program.as_ref().expect("every module parsed");
                out.print(&format!("{}\n", sexp::program(program)));
            }
        }
        Some(Emit::Ir) => out.print(&pipeline::ir(&front, (code.2, code.3))?),
        Some(Emit::Mir) => out.print(&mir(&front)?),
        Some(Emit::Tokens) => unreachable!("handled above"),
        None if let Some(place) = place => {
            let kind = (file, shared, jni);
            if super::target_dir::build(&front, code, kind, &place)? {
                out.note(&format!("{} is up to date", place.display()));
            }
        }
        None if shared => {
            let library =
                output.map_or_else(|| pipeline::shared_output(file, code.2), Path::to_path_buf);
            pipeline::build_shared(&front, code, (file, &library), jni)?;
        }
        None => {
            let exe =
                output.map_or_else(|| pipeline::default_output(file, code.2), Path::to_path_buf);
            pipeline::build(&front, code, &exe)?;
        }
    }
    Ok(0)
}

/// `--emit=mir`: the program lowered to the experimental MIR, or the first
/// construct it can't lower yet, which is a limitation of lughac (exit 2).
fn mir(front: &Front) -> Result<String, Failure> {
    let units = pipeline::units(&front.modules);
    let bodies =
        crate::mir::lower(&units, pipeline::checked(front), &front.modules).map_err(|e| {
            Failure::Internal(
                front.source.clone(),
                Box::new(super::render::Report::internal(
                    format!("unsupported in MIR: {}", e.what),
                    Some(e.span),
                )),
            )
        })?;
    for body in bodies.iter() {
        // Lowering keeps the MIR's rules: a broken one is a bug in lughac.
        if let Err(invalid) = crate::mir::verify(body) {
            let message = format!("MIR for `{}` breaks a rule: {invalid:?}", body.name);
            return Err(pipeline::internal(&front.source, message));
        }
    }
    Ok(crate::mir::print(&bodies))
}

/// `--emit=tokens`: each module's tokens, with lines and columns in its own
/// file. Only lexing matters, so a module that doesn't parse still shows.
fn tokens(out: &mut Output, file: &Path, mode: Mode) -> Result<u8, Failure> {
    let (source, loaded) = pipeline::loaded(file, mode)?;
    let (lexing, other): (Vec<_>, Vec<_>) = loaded
        .diagnostics
        .into_iter()
        .partition(|d| d.code.starts_with("E01"));
    if !lexing.is_empty() {
        return Err(Failure::Program(source, lexing));
    }
    out.diagnostics(
        &source,
        &other
            .into_iter()
            .filter(|d| d.severity == crate::diagnostic::Severity::Warning)
            .collect::<Vec<_>>(),
    );
    for module in &loaded.modules {
        out.print(&header(&loaded.modules, &module.path));
        let bundled = module.path.first().is_some_and(|p| p == "std");
        let lexed = if bundled {
            crate::lexer::lex_bundled(&module.text)
        } else {
            crate::lexer::lex(&module.text)
        };
        let (tokens, _) = lexed.expect("it lexed while loading");
        for token in tokens
            .iter()
            .filter(|t| t.kind != crate::lexer::TokenKind::Eof)
        {
            let (line, col) = line_col(&module.text, token.span.start);
            out.print(&format!("{line}:{col} {:?}\n", token.kind));
        }
    }
    Ok(0)
}

/// `; module <name>` before each module's output when there is more than
/// one module (`main` for the main file); nothing for a single file.
fn header(modules: &[crate::modules::Module], path: &[String]) -> String {
    match (modules.len(), path) {
        (1, _) => String::new(),
        (_, []) => "; module main\n".to_string(),
        (_, path) => format!("; module {}\n", path.join(".")),
    }
}
