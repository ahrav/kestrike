//! File and argument errors precede name-pattern validation at the entry.

use super::*;
use std::ffi::OsStr;

fn recorded(group: &str, count: usize) {
    let dir = files();
    let rows: Vec<_> = fixture::rows()
        .into_iter()
        .filter(|r| r.group == group)
        .collect();
    assert_eq!(rows.len(), count);
    for row in rows {
        fs::write(dir.0.join(&row.record), &row.data).unwrap();
        let mut cmd = command(
            &dir.0,
            &["check", &row.record, &row.pattern, &row.bound.to_string()],
        );
        if let Some(what) = row.what {
            cmd.arg(what);
        }
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(i32::from(row.code)), "{out:?}");
        assert_eq!(out.stderr, b"");
        fixture::assert_line(
            &row.data,
            str::from_utf8(&out.stdout)
                .unwrap()
                .strip_suffix('\n')
                .unwrap(),
            &row.line,
        );
    }
}

#[test]
fn the_peak_bound_names_the_library_process_s_figure_and_fails_above_it() {
    recorded("bound", 5);
    let dir = files();
    let out = run(command(
        &dir.0,
        &["check", "peak-rss.txt", "kestrike-[0-9a-f]+", "4096"],
    ));
    outcome(
        &out,
        1,
        b"no peak resident memory recorded: No such file or directory: 'peak-rss.txt'\n",
    );
}

#[test]
fn the_peak_check_refuses_a_record_with_a_line_that_is_no_whole_row() {
    recorded("malformed", 14);
}

#[test]
fn counts_file_errors_and_pattern_errors_have_distinct_exits() {
    let dir = files();
    for args in [
        &[][..],
        &["run"],
        &["holds", "."],
        &["check", "r", "name"],
        &["check", "r", "name", "1", "a", "b"],
    ] {
        let out = run(command(&dir.0, args));
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(out.stdout, b"");
        assert_eq!(out.stderr,b"usage: peak-rss run BINARY [ARGS...] | check RECORD NAME BOUND_MIB [WHAT] | holds DIRECTORY\n");
    }
    let out = run(command(&dir.0, &["check", "r", ".", "bad"]));
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.starts_with(b"peak-rss: invalid int value"));
    let out = run(command(&dir.0, &["check", "r", ".", "0"]));
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.starts_with(b"no peak resident memory recorded:"));
    fs::write(dir.0.join("r"), b"a\texit 1\t1025\n").unwrap();
    for name in [OsStr::new("."), OsStr::from_bytes(b"\xff")] {
        let mut cmd = command(&dir.0, &["check", "r"]);
        cmd.arg(name).arg("0");
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.starts_with(b"peak-rss: unsupported NAME"));
    }
    let mut cmd = command(&dir.0, &["check", "./r/.", "a", " +٢ "]);
    cmd.arg(OsStr::from_bytes(b"w\xfe"));
    outcome(
        &run(cmd),
        0,
        b"w\xfe a (exit 1) peaked at 2 MiB resident, within its bound of 2 MiB\n",
    );
}
