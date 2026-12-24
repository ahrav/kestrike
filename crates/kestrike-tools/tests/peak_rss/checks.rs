//! File and argument errors precede name-pattern validation at the entry.

use super::*;
use std::ffi::OsStr;

fn recorded(group: &str, count: usize) {
    let rows: Vec<_> = fixture::rows()
        .into_iter()
        .filter(|r| r.group == group)
        .collect();
    assert_eq!(rows.len(), count);
    let dir = files();
    fs::create_dir(dir.0.join("evidence")).unwrap();
    let path = "evidence/peak-rss.txt";
    for row in rows {
        use std::io::Write;
        assert_eq!(row.record, "peak-rss.txt");
        fs::File::create_new(dir.0.join(path))
            .unwrap()
            .write_all(&row.data)
            .unwrap();
        let mut cmd = command(
            &dir.0,
            &["check", path, &row.pattern, &row.bound.to_string()],
        );
        if let Some(what) = row.what {
            cmd.arg(what);
        }
        let out = run(cmd);
        fs::remove_file(dir.0.join(path)).unwrap();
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
        &[
            "check",
            "evidence/./peak-rss.txt",
            "kestrike-[0-9a-f]+",
            "4096",
        ],
    ));
    outcome(
        &out,
        1,
        b"no peak resident memory recorded: No such file or directory: 'evidence/peak-rss.txt'\n",
    );
}

#[test]
fn the_peak_check_refuses_a_record_behind_a_link_a_record_of_another_type_and_one_over_its_bound() {
    let dir = files();
    let row = b"kestrike-0123abcd\texit 0\t1024\n";
    fs::write(dir.0.join("target.txt"), row).unwrap();
    symlink("target.txt", dir.0.join("linked.txt")).unwrap();
    let sized = |bytes: usize| {
        let end = b"\texit 0\t1\n";
        let mut record = row.to_vec();
        record.extend(std::iter::repeat_n(b'f', bytes - row.len() - end.len()));
        record.extend_from_slice(end);
        assert_eq!(record.len(), bytes);
        record
    };
    fs::write(dir.0.join("bound.txt"), sized(1 << 20)).unwrap();
    fs::write(dir.0.join("over.txt"), sized((1 << 20) + 1)).unwrap();
    let refused = |record: &str, reason: &str| {
        format!("no peak resident memory recorded: {reason}: '{record}'\n").into_bytes()
    };
    let within =
        b"the library's test process kestrike-0123abcd (exit 0) peaked at 1 MiB resident, within its bound of 4096 MiB\n";
    let rows: [(&str, i32, Vec<u8>); 6] = [
        ("target.txt", 0, within.to_vec()),
        (
            "linked.txt",
            1,
            refused("linked.txt", "Too many levels of symbolic links"),
        ),
        ("/dev/null", 1, refused("/dev/null", "not a regular file")),
        (".", 1, refused(".", "Is a directory")),
        ("bound.txt", 0, within.to_vec()),
        ("over.txt", 1, refused("over.txt", "over 1048576 bytes")),
    ];
    for (record, code, line) in rows {
        let out = run(command(
            &dir.0,
            &["check", record, "kestrike-[0-9a-f]+", "4096"],
        ));
        outcome(&out, code, &line);
    }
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
        &["holds"],
        &["holds", "r", "name", "1"],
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
    assert_eq!(out.stdout, b"");
    assert_eq!(out.stderr, b"peak-rss: invalid int value: 'bad'\n");
    let out = run(command(&dir.0, &["check", "r", ".", "0"]));
    outcome(
        &out,
        1,
        b"no peak resident memory recorded: No such file or directory: 'r'\n",
    );
    fs::write(dir.0.join("r"), b"\xff").unwrap();
    for (name, expected) in [
        (OsStr::new("x(a)"), "'x(a)': '(a)'"),
        (OsStr::new("["), "'[': unclosed character class"),
        (OsStr::from_bytes(b"\xff"), "'\\udcff': not UTF-8"),
    ] {
        let mut cmd = command(&dir.0, &["check", "r"]);
        cmd.arg(name).arg("0");
        outcome(
            &run(cmd),
            2,
            format!("peak-rss: unsupported NAME {expected}\n").as_bytes(),
        );
    }
    fs::write(dir.0.join("r"), b"a\texit 1\t1025\n").unwrap();
    let mut cmd = command(&dir.0, &["check", "./r/.", "a", " +٢ "]);
    cmd.arg(OsStr::from_bytes(b"w\xfe"));
    outcome(
        &run(cmd),
        0,
        b"w\xfe a (exit 1) peaked at 2 MiB resident, within its bound of 2 MiB\n",
    );
}
