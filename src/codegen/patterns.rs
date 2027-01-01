//! `match` with nested patterns or guards: lowered arm by arm.
//! Each arm tests its whole pattern outside in, binds, runs its guard, and
//! on any failure falls through to the next arm. Flat, unguarded matches
//! keep the single `switch` in `codegen::matching`.
