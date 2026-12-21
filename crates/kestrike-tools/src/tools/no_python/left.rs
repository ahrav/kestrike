//! [`LEFT`] is the port list: each line of the tree that starts a Python interpreter, with its
//! file, as the line stands there. The rule fails a tree that holds a starting line outside the
//! list and a tree that lacks a line of it, so a commit that ports a line removes its row here.
//! An entry reads this file's text from the tree it judges, by the form `listed` of the rule
//! reads: the line that opens the constant, rows of a path and a raw string, and `];`.

/// Each row is a file's path from the top of the tree and one of its lines without the line
/// feed. A line that stands twice in a file has two rows. The six rows are the starts of the
/// recorder and replay arms that replay a script of an older commit, which no plain run of the
/// suite reaches; each line keeps its path and its bytes until the change that ports it.
pub const LEFT: &[(&str, &str)] = &[
    (
        "crates/kestrike-tools/tests/judge_tlc/replay.rs",
        r#"            let mut command = Command::new("python3");"#,
    ),
    (
        "crates/kestrike-tools/tests/judge_tlc/replay.rs",
        r#"    let mut command = Command::new("python3");"#,
    ),
    (
        "crates/kestrike-tools/tests/peak_rss/recorder.rs",
        r#"    let version = Command::new("python3")"#,
    ),
    (
        "crates/kestrike-tools/tests/peak_rss/replay.rs",
        r#"            let mut command = Command::new("python3");"#,
    ),
    (
        "crates/kestrike-tools/tests/scan_barriers/recorder.rs",
        r#"    let mut command = Command::new("python3");"#,
    ),
    (
        "crates/kestrike-tools/tests/scan_barriers/recorder.rs",
        r#"    let mut version = Command::new("python3");"#,
    ),
];
