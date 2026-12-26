use super::{Place, Record, is_path};

const ID: &str = "0123456789abcdef0123456789abcdef01234567";

const OWN: &str = "docs/record.md";

fn read(text: &str) -> Record {
    super::read(OWN, text)
}

fn place(line: usize, path: &str, words: &str) -> Place {
    Place {
        line,
        path: path.into(),
        words: words.to_owned(),
    }
}

fn faults(text: &str) -> Vec<(usize, String)> {
    read(text).faults
}

#[test]
fn a_quotation_takes_the_path_named_last_before_it() {
    let text = "`src/a.rs`, `item`: \"one\" \"two\"; `src/b.rs`: \"three\"\n\nlater \"four\"\n";
    let expected = [
        place(1, "src/a.rs", "one"),
        place(1, "src/a.rs", "two"),
        place(1, "src/b.rs", "three"),
        place(3, "src/b.rs", "four"),
    ];
    assert_eq!(read(text).places, expected);
    assert_eq!(faults(text), []);
}

#[test]
fn the_quotations_behind_one_path_span_share_one_copy_of_its_text() {
    let record = read("`src/a.rs`: \"one\" \"two\"\n\"three\" `src/b.rs`: \"four\"\n");
    let expected = [
        place(1, "src/a.rs", "one"),
        place(1, "src/a.rs", "two"),
        place(2, "src/a.rs", "three"),
        place(2, "src/b.rs", "four"),
    ];
    assert_eq!(record.places, expected);
    let held: Vec<*const u8> = record
        .places
        .iter()
        .map(|place| place.path.as_ptr())
        .collect();
    assert_eq!([held[1], held[2]], [held[0]; 2], "one span, one copy");
    assert_ne!(held[3], held[0]);
}

#[test]
fn a_heading_ends_the_reach_of_the_path_before_it() {
    let text = "`src/a.rs`: \"one\"\n## Next\n\"two\"\n`src/b.rs` \"three\"\n";
    let record = read(text);
    assert_eq!(
        record.places,
        [place(1, "src/a.rs", "one"), place(4, "src/b.rs", "three")]
    );
    let fault = "\"two\" follows no path in its section".to_owned();
    assert_eq!(record.faults, [(3, fault)]);
}

#[test]
fn the_span_that_opens_first_holds_the_marks_inside_it() {
    let text =
        "`src/a.rs`: \"[`decide`] reads `x/y.rs`\" “ev == \"transfer\" implies” `a \"b\" c`\n";
    let record = read(text);
    assert_eq!(
        record.places,
        [
            place(1, "src/a.rs", "[`decide`] reads `x/y.rs`"),
            place(1, "src/a.rs", "ev == \"transfer\" implies"),
        ]
    );
    assert_eq!(record.faults, []);
}

#[test]
fn single_curved_marks_delimit_nothing_and_double_curved_marks_a_quotation() {
    let text = "`src/a.rs`: ‘single marked words’ ‘outer “inner” words’ \"kept\" it’s\n";
    let record = read(text);
    assert_eq!(
        record.places,
        [place(1, "src/a.rs", "inner"), place(1, "src/a.rs", "kept")]
    );
    assert_eq!(record.faults, []);
}

#[test]
fn the_cell_word_is_counted_and_is_no_place() {
    let record =
        read("its cell reads \"not stated\"\n`src/a.rs`: \"not stated\" \"not stated here\"\n");
    assert_eq!(record.cells, 2);
    assert_eq!(record.places, [place(2, "src/a.rs", "not stated here")]);
    assert_eq!(record.faults, []);
}

#[test]
fn a_code_span_behind_the_three_words_is_a_commit_declaration() {
    let commits = |text: &str| read(text).commits;
    let wrapped = format!("The places were read at  commit\n`{ID}`, for one kind.\n");
    assert_eq!(commits(&wrapped), [(2, ID.to_owned())]);
    let twice = format!("read at commit `{ID}`\n(read at commit `{ID}`)\n");
    assert_eq!(commits(&twice), [(1, ID.to_owned()), (2, ID.to_owned())]);
    let upper = ID.to_ascii_uppercase();
    assert_eq!(
        commits(&format!("read at commit `{upper}`\n")),
        [(1, upper)]
    );
    let short = &ID[..12];
    assert_eq!(
        commits(&format!("read at commit `{short}`\n")),
        [(1, short.to_owned())]
    );
    let path = read("read at commit `src/a.rs` \"one\"\n");
    assert_eq!(path.commits, [(1, "src/a.rs".to_owned())]);
    assert_eq!(path.places, [place(1, "src/a.rs", "one")]);
    for other in [
        format!("reached `{ID}`, the commit both cite\n"),
        format!("read at commit \"x\" `{ID}`\n"),
        format!("read at the commit `{ID}`\n"),
        format!("reread at commit `{ID}`\n"),
        format!("at commit `{ID}`\n"),
    ] {
        assert_eq!(commits(&other), [], "{other}");
    }
}

#[test]
fn a_line_that_breaks_the_form_is_a_fault_with_its_number() {
    let inside = |span: &str| format!("the line ends inside {span}");
    assert_eq!(
        faults("ok\n`src/a.rs` \"open\n"),
        [(2, inside("a quotation"))]
    );
    assert_eq!(faults("`src/a.rs` “open\"\n"), [(1, inside("a quotation"))]);
    assert_eq!(faults("`src/a.rs open\n"), [(1, inside("a code span"))]);
    let stray = "a closing quotation mark stands outside a quotation".to_owned();
    let record = read("`src/a.rs` stray” \"kept\"\n");
    assert_eq!(record.faults, [(1, stray)]);
    assert_eq!(record.places, [place(1, "src/a.rs", "kept")]);
    let empty = "a quotation holds no words".to_owned();
    assert_eq!(faults("`src/a.rs` \"\"\n"), [(1, empty)]);
    assert_eq!(read(""), Record::default());
}

#[test]
fn a_word_that_ends_in_read_opens_no_commit_declaration() {
    let commits = |text: &str| read(text).commits;
    for other in [
        format!("sys_read at commit `{ID}`\n"),
        format!("a _read at commit `{ID}`\n"),
        format!("unread at commit `{ID}`\n"),
        format!("2read at commit `{ID}`\n"),
        format!("e\u{301}read at commit `{ID}`\n"),
        format!("\u{e9}read at commit `{ID}`\n"),
        format!("\u{200d}read at commit `{ID}`\n"),
        format!("\u{2014}read at commit `{ID}`\n"),
        format!("ead at commit `{ID}`\n"),
    ] {
        assert_eq!(commits(&other), [], "{other}");
    }
    for declared in [
        format!("(read at commit `{ID}`)\n"),
        format!("rows:read at commit `{ID}`\n"),
        format!("the rows \u{2014} read at commit `{ID}`\n"),
        format!("the rows\u{a0}read at commit `{ID}`\n"),
        format!("the rows\u{3000}read at commit `{ID}`\n"),
        format!("\u{201c}kept\u{201d}read at commit `{ID}`\n"),
        format!("stray\u{201d}read at commit `{ID}`\n"),
    ] {
        assert_eq!(commits(&declared), [(1, ID.to_owned())], "{declared}");
    }
}

#[test]
fn the_three_words_declare_in_either_case_with_emphasis_and_one_mark_behind_them() {
    let commits = |text: &str| read(text).commits;
    for words in [
        "Read at commit",
        "READ AT COMMIT",
        "read at commit:",
        "read at commit,",
        "read at commit (",
        "read at **commit**",
        "**Read at commit**:",
        "*read* at\ncommit ,",
        "**Read at commit:**",
        "*read at commit,*",
        "read at commit **",
        "read at commit: **",
        "read at commit (**",
        "read at commit **:**",
        "read at\ncommit:\n*",
    ] {
        let declared = format!("{words} `{ID}`\n");
        let line = declared.lines().count();
        assert_eq!(commits(&declared), [(line, ID.to_owned())], "{declared}");
    }
    for words in [
        "read at commit;",
        "read at commit::",
        "read at commit (the",
        "read at _commit_",
        "read: at commit",
        "read at commits",
        "**read at commit:**:",
        "read at commit:*:",
        "read at commit **;",
    ] {
        let other = format!("{words} `{ID}`\n");
        assert_eq!(commits(&other), [], "{other}");
    }
}

#[test]
fn a_faulted_mark_ends_the_words_a_commit_declaration_follows() {
    let inside = |span: &str| format!("the line ends inside {span}");
    let stray = "a closing quotation mark stands outside a quotation".to_owned();
    let kept = [place(2, "src/a.rs", "one")];
    for (opening, fault) in [
        (
            "These were read at commit \"unfinished",
            inside("a quotation"),
        ),
        (
            "These were read at commit `unfinished",
            inside("a code span"),
        ),
        ("These were read at commit ”", stray.clone()),
    ] {
        let record = read(&format!("{opening}\n`src/a.rs` \"one\"\n"));
        assert_eq!(record.commits, [], "{opening}");
        assert_eq!(record.faults, [(1, fault)], "{opening}");
        assert_eq!(record.places, kept, "{opening}");
    }
    for marked in [
        format!("read at commit ” `{ID}`\n"),
        format!("read” at commit `{ID}`\n"),
        format!("read at com”mit `{ID}`\n"),
    ] {
        let record = read(&marked);
        assert_eq!(record.commits, [], "{marked}");
        assert_eq!(record.faults, [(1, stray.clone())], "{marked}");
    }
    for opening in ["read at commit \"unfinished", "read at commit `unfinished"] {
        let record = read(&format!("{opening}\n`{ID}`\n"));
        assert_eq!(record.commits, [], "{opening}");
    }
    let declared = read(&format!("stray ” read at commit `{ID}`\n"));
    assert_eq!(declared.commits, [(1, ID.to_owned())]);
}

#[test]
fn a_quotation_behind_the_record_s_own_path_is_a_fault() {
    let text = format!("`{OWN}`: \"its own words\" \"not stated\"\n`src/a.rs`: \"kept\"\n");
    let record = read(&text);
    let fault = "\"its own words\" follows the record's own path".to_owned();
    assert_eq!(record.faults, [(1, fault.clone())]);
    assert_eq!(record.places, [place(2, "src/a.rs", "kept")]);
    assert_eq!(record.cells, 1);
    for spelled in [
        "DOCS/RECORD.MD",
        "docs/Record.md",
        "docs/record.md.",
        "docs./record.md",
        "Docs../RECORD.md...",
    ] {
        let record = read(&format!("`{spelled}`: \"its own words\" \"not stated\"\n"));
        assert_eq!(record.faults, [(1, fault.clone())], "{spelled}");
        assert_eq!(record.places, [], "{spelled}");
        assert_eq!(record.cells, 1, "{spelled}");
    }
    for other in [
        "docs/record.md.txt",
        "docs/.record.md",
        "docs/record.md./x",
        "docs/record",
    ] {
        let record = read(&format!("`{other}`: \"kept\"\n"));
        assert_eq!(record.places, [place(1, other, "kept")], "{other}");
    }
}

#[test]
fn a_path_is_two_or_more_plain_parts() {
    for path in [
        "src/a.rs",
        "quint/README.md",
        ".githooks/pre-push",
        "a/b/c_d-e.f",
    ] {
        assert!(is_path(path), "{path}");
    }
    for other in [
        "a.rs",
        "/src/a.rs",
        "src/a.rs/",
        "src//a.rs",
        "src/./a.rs",
        "../a.rs",
        "src/../a.rs",
        "src/a b.rs",
        "src/é.rs",
        "Type::item",
        "a/b\0",
        "",
    ] {
        assert!(!is_path(other), "{other}");
    }
}
