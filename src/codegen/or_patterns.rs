//! Or-patterns and `mut` bindings in codegen:
//! alternatives are tried in turn, each binding into the arm's one local per
//! name, and a `mut` binding is the arm's own deep copy.
