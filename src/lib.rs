//! lugha — the compiler library behind `lughac`.
//!
//! Compiles one `.la` source file to a native executable in stages: lex,
//! parse, check, lower to LLVM IR, emit, link. The language it compiles is
//! defined by the specification embedded as [`SPEC`].

pub mod ast;
pub mod check;
pub mod codegen;
pub mod diagnostic;
pub mod driver;
pub mod explain;
pub mod format;
pub mod formatter;
pub mod lexer;
pub mod link;
pub mod mir;
pub mod modules;
pub mod parser;
pub mod skill;
pub mod span;
pub mod template;
pub mod timing;

/// The standard library: each `std` module's name and source, loaded
/// only when a program imports `std.<name>`.
pub const STD: &[(&str, &str)] = &[
    ("math", include_str!("std/math.la")),
    ("random", include_str!("std/random.la")),
    ("task", include_str!("std/task.la")),
    ("time", include_str!("std/time.la")),
    ("tls", include_str!("std/tls.la")),
    ("crypto", include_str!("std/crypto.la")),
    ("http", include_str!("std/http.la")),
    ("toml", include_str!("std/toml.la")),
    // Internal to `std.http`: a `$` name no program can write.
    ("$http_wire", include_str!("std/http_wire.la")),
    ("$http_limits", include_str!("std/http_limits.la")),
    ("$http_client", include_str!("std/http_client.la")),
    ("$http_stream", include_str!("std/http_stream.la")),
    // Internal to `std.toml`.
    ("$toml_value", include_str!("std/toml_value.la")),
    ("$toml_strings", include_str!("std/toml_strings.la")),
    ("$toml_scan", include_str!("std/toml_scan.la")),
    ("$toml_parse", include_str!("std/toml_parse.la")),
    ("json", include_str!("std/json.la")),
    // Internal to `std.json`.
    ("$json_value", include_str!("std/json_value.la")),
    ("$json_parse", include_str!("std/json_parse.la")),
    ("$json_write", include_str!("std/json_write.la")),
    ("$json_from", include_str!("std/json_from.la")),
    ("$json_options", include_str!("std/json_options.la")),
];

/// The prelude, written in Lugha and loaded with every program: one module
/// from its files, holding the array and iterator helpers, Unicode text,
/// operator bounds, maps and sets, equality and hashing, printing, the
/// capabilities, scopes, and the interfaces function types are.
pub const PRELUDE: &str = concat!(
    include_str!("prelude/core.la"),
    include_str!("prelude/iter.la"),
    include_str!("prelude/more.la"),
    include_str!("prelude/text.la"),
    include_str!("prelude/ops.la"),
    include_str!("prelude/maps.la"),
    include_str!("prelude/eq.la"),
    include_str!("prelude/debug.la"),
    include_str!("prelude/capabilities.la"),
    include_str!("prelude/capabilities_real.la"),
    include_str!("prelude/net.la"),
    include_str!("prelude/net_real.la"),
    include_str!("prelude/test_caps.la"),
    include_str!("prelude/narrow.la"),
    include_str!("prelude/scopes.la"),
    include_str!("prelude/channels.la"),
    include_str!("prelude/functions.la"),
    include_str!("prelude/sendable.la"),
    include_str!("prelude/held.la"),
    include_str!("prelude/strings.la"),
    include_str!("prelude/arrays.la")
);

/// The language specification, for the unit tests that check the compiler
/// against it; it isn't shipped.
#[cfg(test)]
pub(crate) const SPEC: &str = include_str!("../docs/specs/Language v18 Specification.md");
