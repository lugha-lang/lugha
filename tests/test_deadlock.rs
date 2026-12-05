//! `lughac test` and a deadlock: the test fails with the runtime's report
//! under it, the test's own thread named after the test, not `main`.

use std::path::PathBuf;
use std::process::Command;

/// A temporary folder holding `t.la`, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn with(source: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("lugha-tdl-{}", std::process::id()));
        // A leftover from an earlier run would change what the test sees.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("writable");
        std::fs::write(dir.join("t.la"), source).expect("writable");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        // Best effort: a leftover temp dir must not mask the real failure.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SOURCE: &str = "fun wait_on(rx: Receiver<i64>) {
    rx.recv();
}

@test
fun stuck(root: Scope) {
    let (tx, rx) = Chan<i64>.new(0);
    root.spawn(wait_on(rx));
    rx.recv();
    tx.send(1);
}
";

#[test]
fn a_deadlocked_test_fails_with_the_report() {
    let dir = Temp::with(SOURCE);
    let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(["test", "t.la"])
        .current_dir(&dir.0)
        .env("HOME", &dir.0)
        .output()
        .expect("lughac runs");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "test t.stuck ... FAILED
    panic: deadlock: every green thread is waiting
      test `t.stuck` waits at t.la:9:5 to receive on the channel made at t.la:7:20
      `wait_on` (task 2, spawned at t.la:8:5) waits at t.la:2:5 to receive on the channel made at t.la:7:20

1 test: 0 passed, 1 failed
"
    );
}
