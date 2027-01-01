//! Closures in codegen: a closure literal
//! copies its captures into one counted environment, written once, and its body
//! becomes `lugha_closure_<enclosing>.<n>`, which takes that environment
//! first, like every function value's code.
