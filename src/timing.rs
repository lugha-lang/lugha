//! How long each stage of a build takes, when `LUGHA_TIME=1`: every stage
//! records its wall time as it ends, and the driver prints them to stderr
//! once the command is done. Off, a stage costs one flag read.
//!
//! The records are process-wide, so stages run on other threads count too;
//! a stage run several times (one per test executable) is summed.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

static ON: OnceLock<bool> = OnceLock::new();
static STAGES: Mutex<Vec<(&'static str, Duration)>> = Mutex::new(Vec::new());
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether stages are timed: `$LUGHA_TIME` is `1`, read once.
pub fn on() -> bool {
    *ON.get_or_init(|| enabled(std::env::var("LUGHA_TIME").ok().as_deref()))
}

/// Only `1` turns timing on, as for lughac's other measuring variables.
fn enabled(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Runs `f`, recording its wall time under `name` when timing is on.
pub fn stage<T>(name: &'static str, f: impl FnOnce() -> T) -> T {
    if !on() {
        return f();
    }
    let start = Instant::now();
    let out = f();
    record(name, start.elapsed());
    out
}

fn record(name: &'static str, took: Duration) {
    // A panic while holding the lock leaves the list whole: it only grows.
    let mut stages = STAGES.lock().unwrap_or_else(PoisonError::into_inner);
    stages.push((name, took));
}

/// Records `line`, a fact about the build such as how many units were
/// reused, printed after the stages when timing is on.
pub fn note(line: String) {
    if on() {
        NOTES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
    }
}

/// Every note recorded so far, in order, emptying the record.
pub fn take_notes() -> Vec<String> {
    let mut notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::take(&mut *notes)
}

/// Every stage recorded so far, in order, emptying the record.
pub fn take() -> Vec<(&'static str, Duration)> {
    let mut stages = STAGES.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::take(&mut *stages)
}

/// The report of `stages`, each name once in the order first seen with its
/// times summed (and counted when it ran more than once), then `total`,
/// the command's whole wall time, after `notes`; empty when no stage ran.
pub fn report(stages: &[(&'static str, Duration)], notes: &[String], total: Duration) -> String {
    if stages.is_empty() {
        return String::new();
    }
    let mut summed: Vec<(&str, Duration, usize)> = Vec::new();
    for &(name, took) in stages {
        match summed.iter_mut().find(|(n, ..)| *n == name) {
            Some((_, sum, count)) => {
                *sum += took;
                *count += 1;
            }
            None => summed.push((name, took, 1)),
        }
    }
    let mut out = String::new();
    for (name, took, count) in summed {
        let times = if count > 1 {
            format!("  ({count}×)")
        } else {
            String::new()
        };
        out.push_str(&line(name, took));
        out.push_str(&times);
        out.push('\n');
    }
    for note in notes {
        out.push_str(&format!("lughac: {note}\n"));
    }
    out.push_str(&line("total", total));
    out.push('\n');
    out
}

/// One report line: the name padded to a column, then milliseconds.
fn line(name: &str, took: Duration) -> String {
    format!("lughac: {name:<16}{:>10.1} ms", took.as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_turns_timing_on() {
        assert!(enabled(Some("1")));
        assert!(!enabled(Some("0")));
        assert!(!enabled(Some("yes")));
        assert!(!enabled(None));
    }

    #[test]
    fn nothing_timed_prints_nothing() {
        assert_eq!(report(&[], &[], Duration::from_millis(5)), "");
    }

    #[test]
    fn stages_print_in_order_then_the_total() {
        let stages = [
            ("check", Duration::from_micros(1500)),
            ("link", Duration::from_millis(20)),
        ];
        let out = report(&stages, &[], Duration::from_millis(30));
        assert_eq!(
            out,
            "lughac: check                  1.5 ms\n\
             lughac: link                  20.0 ms\n\
             lughac: total                 30.0 ms\n"
        );
    }

    #[test]
    fn notes_come_after_the_stages_and_before_the_total() {
        let stages = [("check", Duration::from_millis(1))];
        let notes = ["units           1 made, 3 reused".to_string()];
        let out = report(&stages, &notes, Duration::from_millis(2));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[1], "lughac: units           1 made, 3 reused");
        assert!(lines[2].starts_with("lughac: total"));
    }

    #[test]
    fn a_stage_run_twice_is_summed_and_counted() {
        let stages = [
            ("link", Duration::from_millis(2)),
            ("check", Duration::from_millis(1)),
            ("link", Duration::from_millis(3)),
        ];
        let out = report(&stages, &[], Duration::from_millis(9));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "lughac: link                   5.0 ms  (2×)");
        assert_eq!(lines[1], "lughac: check                  1.0 ms");
    }
}
