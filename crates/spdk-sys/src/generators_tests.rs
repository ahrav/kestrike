//! Tests cover both `native/` generators: their recorded script results in
//! `src/generator_rows/`, layout-table rules, pattern matching, text reading, the C tables of
//! the committed outputs, and both programs compiled as `regenerate.sh` compiles them.
//!
//! A row's `limit` file holds the read bound `row_problems` passes to `run_within` in place of
//! `LIMIT`, and a row's `env` file holds the environment of a compiled program's run.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::string::{String, ToString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::vec::Vec;
use std::{format, fs, io, vec};

use crate::macro_closure::{LIMIT, Pattern, is_space, read_text, shown};
use crate::{layout_generator, macro_closure};

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// Requests mode 0700 for a new directory `generators-{case}-{pid}-{count}` under `OUT_DIR`,
/// and retries with a fresh count on `AlreadyExists`.
fn scratch(case: &str) -> PathBuf {
    static MADE: AtomicU32 = AtomicU32::new(0);
    loop {
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("generators-{case}-{}-{count}", std::process::id());
        let dir = Path::new(env!("OUT_DIR")).join(name);
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("cannot make {}: {error}", dir.display()),
        }
    }
}

/// Runs `program` in this process and returns its exit code and standard error.
fn started(program: &str, args: &[OsString], limit: u64) -> (u8, String) {
    let mut stderr = Vec::new();
    let code = match program {
        "macro_closure" => macro_closure::run_within(args, &mut stderr, limit),
        "layout_table" => layout_generator::run_within(args, &mut stderr, limit),
        other => panic!("no program {other}"),
    };
    (code, String::from_utf8(stderr).unwrap())
}

fn rows_dir() -> PathBuf {
    crate_dir().join("src/generator_rows")
}

/// The bytes of a row's file `name`, or `None` where the row holds no such file.
fn row_file(row: &Path, name: &str) -> Option<Vec<u8>> {
    match fs::read(row.join(name)) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("cannot read {}: {error}", row.join(name).display()),
    }
}

/// The program's expected result for `name`: the row's `program/<name>` where the row states a
/// difference there, and the script's recorded `<name>` otherwise.
fn expected(row: &Path, name: &str) -> Option<Vec<u8>> {
    row_file(row, &format!("program/{name}")).or_else(|| row_file(row, name))
}

fn want_stderr(row: &Path, program: &str) -> String {
    if let Some(line) = row_file(row, "program/stderr") {
        return String::from_utf8(line).unwrap();
    }
    let script = String::from_utf8(row_file(row, "stderr").unwrap()).unwrap();
    match script.strip_prefix(&format!("{program}.py: ")) {
        Some(rest) => format!("{program}: {rest}"),
        None => script,
    }
}

/// Runs the row's program on copies of the row's inputs in a new directory, with each relative
/// file argument under it, and returns each way its result differs from the row's.
fn row_problems(row: &Path, binary: Option<&Path>) -> Vec<String> {
    let args = String::from_utf8(fs::read(row.join("args")).unwrap()).unwrap();
    let mut args = args.lines();
    let program = args.next().unwrap();
    let dir = scratch("row");
    let inputs = row.join("in");
    if inputs.is_dir() {
        for entry in fs::read_dir(&inputs).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
        }
    }
    let limit = row_file(row, "limit").map(|limit| String::from_utf8(limit).unwrap());
    let (code, stdout, stderr) = match binary {
        None => {
            let paths = if program == "macro_closure" { 2 } else { 3 };
            let args: Vec<OsString> = args
                .enumerate()
                .map(|(at, arg)| match at < paths && !arg.starts_with('/') {
                    true => dir.join(arg).into_os_string(),
                    false => arg.into(),
                })
                .collect();
            let limit = limit.map_or(LIMIT, |limit| limit.trim().parse().unwrap());
            let (code, stderr) = started(program, &args, limit);
            let stderr = stderr.replace(&format!("{}/", dir.display()), "");
            (Some(i32::from(code)), Vec::new(), stderr)
        }
        Some(binary) => {
            assert!(
                limit.is_none(),
                "{}: a binary takes no bound",
                row.display()
            );
            let env =
                row_file(row, "env").map_or(String::new(), |env| String::from_utf8(env).unwrap());
            let ran = Command::new(binary)
                .current_dir(&dir)
                .args(args)
                .envs(env.lines().map(|line| line.split_once('=').unwrap()))
                .output()
                .unwrap();
            (
                ran.status.code(),
                ran.stdout,
                String::from_utf8(ran.stderr).unwrap(),
            )
        }
    };
    let mut problems = Vec::new();
    if !stdout.is_empty() {
        problems.push(format!(
            "standard output {:?}",
            String::from_utf8_lossy(&stdout)
        ));
    }
    let exit = String::from_utf8(expected(row, "exit").unwrap()).unwrap();
    if code.map(|code| format!("{code}\n")).as_deref() != Some(exit.as_str()) {
        problems.push(format!(
            "exit {code:?}, where the row records {}",
            exit.trim()
        ));
    }
    let want = want_stderr(row, program);
    if stderr != want {
        problems.push(format!(
            "standard error {stderr:?}, where the row records {want:?}"
        ));
    }
    let mut left: Vec<OsString> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    let listed: String = left
        .iter()
        .map(|name| format!("{}\n", name.to_str().unwrap()))
        .collect();
    let want_left = String::from_utf8(expected(row, "left").unwrap()).unwrap();
    if listed != want_left {
        problems.push(format!(
            "left {listed:?}, where the row records {want_left:?}"
        ));
    }
    let script_out = !row.join("program/left").exists();
    for name in &left {
        let recorded = [
            Some(row.join("program/out").join(name)),
            script_out.then(|| row.join("out").join(name)),
            Some(inputs.join(name)),
        ];
        let recorded = recorded
            .into_iter()
            .flatten()
            .find(|path| path.try_exists().unwrap());
        let want = recorded.map(fs::read);
        match (fs::read(dir.join(name)), want) {
            (Ok(bytes), Some(Ok(want))) if bytes == want => {}
            _ => problems.push(format!("{name:?} holds other bytes than the row records")),
        }
    }
    fs::remove_dir_all(&dir).unwrap();
    problems
}

/// Each row records the script's run on its inputs; a row's `program/` files hold the program's
/// result when it differs from the script's, and `program/difference` names the difference.
#[test]
fn every_recorded_row_of_both_scripts_holds_for_its_program() {
    let mut rows: Vec<PathBuf> = fs::read_dir(rows_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    rows.sort();
    assert_eq!(rows.len(), 109);
    let mut problems = Vec::new();
    for row in &rows {
        if row.join("program").exists() && !row.join("program/difference").is_file() {
            problems.push(format!("{}: program/ names no difference", row.display()));
        }
        for problem in row_problems(row, None) {
            problems.push(format!("{}: {problem}", row.display()));
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_pattern_answers_each_full_match_as_python_s_fullmatch_answers_it() {
    for (pattern, name, matched) in [
        ("^(WANT_SUM)$", "WANT_SUM", true),
        ("^(WANT_SUM)$", "WANT_SUMS", false),
        ("^(WANT_SUM)$", "XWANT_SUM", false),
        ("WANT_.*", "WANT_", true),
        ("WANT_.*", "WANT_A\nB", false),
        ("W.NT", "WANT", true),
        ("W.NT", "W\nNT", false),
        ("W.NT", "WNT", false),
        ("(A|B)C", "BC", true),
        ("A|BC", "A", true),
        ("A|BC", "AC", false),
        ("(A|)B", "B", true),
        ("()", "", true),
        ("^$", "", true),
        ("^", "", true),
        ("$", "", true),
        ("", "", true),
        ("", "A", false),
        ("^(RTE_(RX|TX)_.*|X)$", "RTE_TX_OK", true),
        ("é.", "éa", true),
        ("a.c", "aéc", true),
        (".*$", "abc\n", false),
        ("A.*B", "AxxB", true),
        ("A.*B", "AxxBx", false),
        ("(a|ab)(c|bcd)", "abcd", true),
        ("A.*.*", "A", true),
    ] {
        let compiled = Pattern::compile(pattern).unwrap();
        assert_eq!(compiled.full_match(name), matched, "{pattern} on {name:?}");
    }
}

#[test]
fn the_pattern_refuses_each_construct_outside_its_subset_at_its_character() {
    for (pattern, reason) in [
        ("A+", "'+' at character 1"),
        ("A?", "'?' at character 1"),
        ("[A]", "'[' at character 0"),
        ("A]", "']' at character 1"),
        ("\\w", "'\\' at character 0"),
        ("A{1}", "'{' at character 1"),
        ("A}", "'}' at character 1"),
        (
            "A*",
            "a '*' behind another construct than '.' at character 1",
        ),
        (
            "*",
            "a '*' behind another construct than '.' at character 0",
        ),
        (
            ".**",
            "a '*' behind another construct than '.' at character 2",
        ),
        (
            "(.)*",
            "a '*' behind another construct than '.' at character 3",
        ),
        ("A^", "'^' at character 1"),
        ("$A", "'$' at character 0"),
        ("(A$)", "'$' at character 2"),
        ("(?:A)", "'?' at character 1"),
        ("(A", "a group that is not closed at character 2"),
        ("(A$", "a group that is not closed at character 2"),
        ("A)", "a ')' that closes no group at character 1"),
    ] {
        let refused = Pattern::compile(pattern).err();
        let line = format!("cannot read the pattern {pattern}: {reason}");
        assert_eq!(refused.as_deref(), Some(line.as_str()), "{pattern}");
    }
}

#[test]
fn the_reader_takes_utf8_up_to_its_bound_and_reads_each_carriage_return_as_a_line_feed() {
    let read = |bytes: &[u8], limit| read_text(bytes, limit);
    assert_eq!(
        read(b"a\r\nb\rc\r\r\nd\n", 100).as_deref(),
        Ok("a\nb\nc\n\nd\n")
    );
    assert_eq!(read(b"abc", 3).as_deref(), Ok("abc"));
    assert_eq!(
        read(b"abcd", 3).as_deref().map_err(String::as_str),
        Err("it holds more than 3 bytes")
    );
    assert_eq!(
        read(b"a\xffb", 10).as_deref().map_err(String::as_str),
        Err("its bytes from offset 1 on are not UTF-8")
    );
    assert_eq!(read(b"\xef\xbb\xbfa", 10).as_deref(), Ok("\u{feff}a"));
}

#[test]
fn a_pattern_argument_that_is_not_utf8_is_one_line_and_exit_1_in_both_programs() {
    let pattern = OsStr::from_bytes(b"^(WANT|\xff)$").to_os_string();
    let dir = scratch("pattern-bytes");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let file = |name: &str| dir.join(name).into_os_string();
    let closure = [file("all.h"), file("kept.h"), pattern.clone(), "cc".into()];
    let layout = [file("all.h"), file("c"), file("rust"), pattern];
    assert_eq!(
        started("macro_closure", &closure, LIMIT),
        (
            1,
            "macro_closure: the allowlist pattern is not UTF-8\n".to_string()
        )
    );
    assert_eq!(
        started("layout_table", &layout, LIMIT),
        (
            1,
            "layout_table: the enum pattern is not UTF-8\n".to_string()
        )
    );
    let left: Vec<OsString> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["all.h"]);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_long_name_against_deeply_nested_groups_is_answered_from_the_reachable_positions() {
    let nested = |inner: &str| format!("{}{inner}{}", "(".repeat(128), ")".repeat(128));
    let name = "x".repeat(4 << 20);
    assert!(!Pattern::compile(&nested("WANT")).unwrap().full_match(&name));
    assert!(Pattern::compile(&nested("x.*")).unwrap().full_match(&name));
    assert!(!Pattern::compile(&nested("x.*y")).unwrap().full_match(&name));
    let runs = format!("{}x", ".*|".repeat(4));
    assert!(Pattern::compile(&nested(&runs)).unwrap().full_match(&name));
}

#[test]
fn white_space_is_the_29_characters_python_s_str_isspace_takes() {
    let spaces: Vec<u32> = (0..=0x10ffff)
        .filter_map(char::from_u32)
        .filter(|&c| is_space(c))
        .map(u32::from)
        .collect();
    let mut python = vec![
        0x9, 0xa, 0xb, 0xc, 0xd, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x85, 0xa0,
    ];
    python.extend([0x1680].into_iter().chain(0x2000..=0x200a));
    python.extend([0x2028, 0x2029, 0x202f, 0x205f, 0x3000]);
    assert_eq!(spaces, python);
}

#[test]
fn an_argument_s_bytes_outside_utf8_show_as_python_s_escapes() {
    let arg = OsStr::from_bytes(b"a\xffb\xc3");
    assert_eq!(shown(arg), "a\\udcffb\\udcc3");
    assert_eq!(shown(OsStr::new("é.h")), "é.h");
}

/// Runs the layout program on `bindings` in a fresh directory and returns its exit code, its
/// standard error, and the contents of the tables `c` and `rust`, each `None` where unread.
fn layout_at(
    bindings: &str,
    enums: &str,
    c: &str,
    rust: &str,
) -> (u8, String, Option<String>, Option<String>) {
    let dir = scratch("layout");
    fs::write(dir.join("bindings.rs"), bindings).unwrap();
    let files = ["bindings.rs", c, rust].map(|name| dir.join(name).into_os_string());
    let args: Vec<OsString> = files.into_iter().chain([enums.into()]).collect();
    let mut stderr = Vec::new();
    let code = layout_generator::run(&args, &mut stderr);
    let read = |name: &str| match fs::read_to_string(dir.join(name)) {
        Ok(table) => Some(table),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("cannot read {name}: {error}"),
    };
    let result = (
        code,
        String::from_utf8(stderr).unwrap(),
        read(c),
        read(rust),
    );
    fs::remove_dir_all(&dir).unwrap();
    result
}

/// Asserts exit code 0 and an empty standard error, then returns the trimmed C rows and the
/// trimmed Rust rows.
fn layout(bindings: &str, enums: &str) -> (Vec<String>, Vec<String>) {
    let (code, stderr, c, rust) = layout_at(bindings, enums, "layout.inc", "layout_table.rs");
    assert_eq!((code, stderr.as_str()), (0, ""), "{bindings}");
    let rows = |table: String, opening: &str, closing: &str| -> Vec<String> {
        let (_, rows) = table.split_once(opening).unwrap();
        let (rows, _) = rows.rsplit_once(closing).unwrap();
        rows.lines().map(|row| row.trim().to_string()).collect()
    };
    (
        rows(c.unwrap(), "[] = {\n", "};\n"),
        rows(rust.unwrap(), "= &[\n", "];\n"),
    )
}

const NO_ENUM: &str = "^()$";

#[test]
fn a_struct_and_a_union_carry_their_keyword_and_a_t_name_stands_alone_in_c() {
    let bindings = "pub struct s {\n    pub a: u8,\n}\npub union u {\n    pub b: u8,\n}\n\
                    pub struct s_t {\n    pub c: u8,\n}\npub union u_t {\n    pub d: u8,\n}\n";
    let (c, rust) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"s\", NULL, sizeof(struct s), _Alignof(struct s), 0},",
            "{\"s\", \"a\", 0, 0, offsetof(struct s, a)},",
            "{\"u\", NULL, sizeof(union u), _Alignof(union u), 0},",
            "{\"u\", \"b\", 0, 0, offsetof(union u, b)},",
            "{\"s_t\", NULL, sizeof(s_t), _Alignof(s_t), 0},",
            "{\"s_t\", \"c\", 0, 0, offsetof(s_t, c)},",
            "{\"u_t\", NULL, sizeof(u_t), _Alignof(u_t), 0},",
            "{\"u_t\", \"d\", 0, 0, offsetof(u_t, d)},",
        ]
    );
    assert_eq!(
        rust[..2],
        [
            "(\"s\", None, size_of::<s>(), align_of::<s>(), 0),",
            "(\"s\", Some(\"a\"), 0, 0, offset_of!(s, a)),",
        ]
    );
}

#[test]
fn a_generic_parameter_list_is_passed_over_and_a_body_ends_at_its_first_closing_line() {
    let bindings = "pub struct g<T, U> {\n    pub v: T,\n}\n    pub after: u8,\n}\n\
                    pub struct bare;\npub struct x {\n    pub y:\n        u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"g\", NULL, sizeof(struct g), _Alignof(struct g), 0},",
            "{\"g\", \"v\", 0, 0, offsetof(struct g, v)},",
            "{\"x\", NULL, sizeof(struct x), _Alignof(struct x), 0},",
            "{\"x\", \"y\", 0, 0, offsetof(struct x, y)},",
        ]
    );
}

#[test]
fn anonymous_members_are_read_through_when_nested_and_behind_a_path() {
    let bindings = "pub struct o {\n    pub __bindgen_anon_1: o__bindgen_ty_1,\n    \
                    pub __bindgen_anon_2: crate::m::o__bindgen_ty_2,\n    \
                    pub __bindgen_anon_3: absent,\n}\n\
                    pub struct o__bindgen_ty_1 {\n    pub a: u8,\n    \
                    pub __bindgen_anon_1: o__bindgen_ty_1__bindgen_ty_1,\n}\n\
                    pub union o__bindgen_ty_1__bindgen_ty_1 {\n    pub deep: u8,\n}\n\
                    pub struct o__bindgen_ty_2 {\n    pub pathed: u8,\n}\n";
    let (c, rust) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[1..],
        [
            "{\"o\", \"__bindgen_anon_1.a\", 0, 0, offsetof(struct o, a)},",
            "{\"o\", \"__bindgen_anon_1.__bindgen_anon_1.deep\", 0, 0, offsetof(struct o, deep)},",
            "{\"o\", \"__bindgen_anon_2.pathed\", 0, 0, offsetof(struct o, pathed)},",
        ]
    );
    assert_eq!(
        rust[2],
        "(\"o\", Some(\"__bindgen_anon_1.__bindgen_anon_1.deep\"), 0, 0, \
         offset_of!(o, __bindgen_anon_1.__bindgen_anon_1.deep)),"
    );
}

#[test]
fn an_opaque_member_is_passed_over_and_an_opaque_entry_keeps_its_type_row_alone() {
    let bindings = "pub struct o {\n    pub a: u8,\n    pub __bindgen_anon_1: o__bindgen_ty_1,\n}\n\
                    pub struct o__bindgen_ty_1 {\n    pub _bindgen_opaque_blob: [u8; 4],\n    pub hidden: u8,\n}\n\
                    pub struct entry {\n    pub _bindgen_opaque_blob: [u64; 2],\n    pub b: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"o\", NULL, sizeof(struct o), _Alignof(struct o), 0},",
            "{\"o\", \"a\", 0, 0, offsetof(struct o, a)},",
            "{\"entry\", NULL, sizeof(struct entry), _Alignof(struct entry), 0},",
        ]
    );
}

#[test]
fn a_double_underscore_a_leading_underscore_an_unused_marker_or_an_address_alone_has_no_row() {
    let bindings = "pub struct a__b {\n    pub x: u8,\n}\npub struct _lead {\n    pub x: u8,\n}\n\
                    pub struct unused {\n    pub _unused: [u8; 0],\n}\n\
                    pub struct address {\n    pub _address: u8,\n}\n\
                    pub struct address_and {\n    pub _address: u8,\n    pub y: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"address_and\", NULL, sizeof(struct address_and), _Alignof(struct address_and), 0},",
            "{\"address_and\", \"y\", 0, 0, offsetof(struct address_and, y)},",
        ]
    );
}

#[test]
fn a_field_that_opens_with_an_underscore_or_names_bindgen_has_no_row() {
    let bindings = "pub struct f {\n    pub _private: u8,\n    pub _bitfield_1: u8,\n    \
                    pub x_bindgen_y: u8,\n    pub kept: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[1..],
        ["{\"f\", \"kept\", 0, 0, offsetof(struct f, kept)},"]
    );
}

#[test]
fn a_keyword_field_drops_its_trailing_underscore_in_c_alone() {
    let bindings = "pub struct k {\n    pub type_: u8,\n    pub gen_: u8,\n    pub plain_: u8,\n    \
                    pub fn__: u8,\n}\n";
    let (c, rust) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[1..],
        [
            "{\"k\", \"type_\", 0, 0, offsetof(struct k, type)},",
            "{\"k\", \"gen_\", 0, 0, offsetof(struct k, gen)},",
            "{\"k\", \"plain_\", 0, 0, offsetof(struct k, plain_)},",
            "{\"k\", \"fn__\", 0, 0, offsetof(struct k, fn__)},",
        ]
    );
    assert_eq!(
        rust[1],
        "(\"k\", Some(\"type_\"), 0, 0, offset_of!(k, type_)),"
    );
    let keywords = [
        "type", "match", "ref", "mod", "fn", "use", "impl", "loop", "move", "box", "where", "priv",
        "crate", "gen",
    ];
    let fields: String = keywords
        .iter()
        .map(|word| format!("    pub {word}_: u8,\n"))
        .collect();
    let (c, _) = layout(&format!("pub struct k {{\n{fields}}}\n"), NO_ENUM);
    let rows = keywords
        .iter()
        .map(|word| format!("{{\"k\", \"{word}_\", 0, 0, offsetof(struct k, {word})}},"));
    assert!(c[1..].iter().cloned().eq(rows), "{c:#?}");
}

#[test]
fn a_repeated_name_keeps_its_first_place_and_its_last_body() {
    let bindings = "pub struct r {\n    pub first: u8,\n}\npub struct s {\n    pub x: u8,\n}\n\
                    pub union r {\n    pub second: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[..2],
        [
            "{\"r\", NULL, sizeof(union r), _Alignof(union r), 0},",
            "{\"r\", \"second\", 0, 0, offsetof(union r, second)},",
        ]
    );
    assert_eq!(c.len(), 4);
}

#[test]
fn an_enum_row_follows_every_structure_row_where_the_pattern_matches_the_whole_alias() {
    let bindings = "pub type shade_dark = u32;\npub type shade_light = u32;\npub type hue = u32;\n\
                    pub type shade_empty = ;\npub struct s {\n    pub x: u8,\n}\n";
    let (c, rust) = layout(bindings, "^(shade_.*|h)$");
    assert_eq!(
        c[2..],
        [
            "{\"shade_dark\", NULL, sizeof(enum shade_dark), _Alignof(enum shade_dark), 0},",
            "{\"shade_light\", NULL, sizeof(enum shade_light), _Alignof(enum shade_light), 0},",
        ]
    );
    assert_eq!(
        rust[2],
        "(\"shade_dark\", None, size_of::<shade_dark>(), align_of::<shade_dark>(), 0),"
    );
}

#[test]
fn a_member_that_leads_back_to_a_type_on_its_path_is_one_line_and_exit_1() {
    let bindings = "pub struct a {\n    pub __bindgen_anon_1: b,\n}\npub struct b {\n    pub x: u8,\n    \
                    pub __bindgen_anon_1: a,\n}\n";
    let (code, stderr, c, rust) = layout_at(bindings, NO_ENUM, "layout.inc", "layout_table.rs");
    assert_eq!(
        (code, stderr.as_str()),
        (
            1,
            "layout_table: the member __bindgen_anon_1.__bindgen_anon_1 of a leads back to a\n"
        )
    );
    assert_eq!((c, rust), (None, None));
    let twice = "pub struct a {\n    pub __bindgen_anon_1: b,\n    pub __bindgen_anon_2: b,\n}\n\
                 pub struct b {\n    pub x: u8,\n}\n";
    let (c, _) = layout(twice, NO_ENUM);
    assert_eq!(
        c[1..3],
        [
            "{\"a\", \"__bindgen_anon_1.x\", 0, 0, offsetof(struct a, x)},",
            "{\"a\", \"__bindgen_anon_2.x\", 0, 0, offsetof(struct a, x)},",
        ]
    );
    let acyclic = bindings.replace("__bindgen_anon_1: a,", "__bindgen_anon_1: c,");
    let (c, _) = layout(&acyclic, NO_ENUM);
    assert_eq!(
        c[1],
        "{\"a\", \"__bindgen_anon_1.x\", 0, 0, offsetof(struct a, x)},"
    );
}

#[test]
fn the_c_table_stays_where_the_rust_table_cannot_be_written() {
    let bindings = "pub struct s {\n    pub x: u8,\n}\n";
    let (code, stderr, c, rust) = layout_at(bindings, NO_ENUM, "layout.inc", "absent/table.rs");
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("layout_table: cannot write the layout tables: "),
        "{stderr}"
    );
    assert!(c.unwrap().contains("offsetof(struct s, x)"));
    assert_eq!(rust, None);
    let (code, _, c, rust) = layout_at(bindings, NO_ENUM, "absent/layout.inc", "layout_table.rs");
    assert_eq!((code, c, rust), (1, None, None));
}

fn regenerate_pattern(variable: &str, wrapped: &str) -> String {
    let script = fs::read_to_string(crate_dir().join("regenerate.sh")).unwrap();
    assert!(script.contains(wrapped), "regenerate.sh holds no {wrapped}");
    let (first, more) = (format!("{variable}='"), format!("{variable}+='"));
    let assigns = |line: &&str| {
        line.strip_prefix(variable)
            .is_some_and(|rest| rest.starts_with('=') || rest.starts_with("+="))
    };
    let parts: String = script
        .lines()
        .filter(assigns)
        .map(|line| {
            let part = line.strip_prefix(&first).or(line.strip_prefix(&more));
            let part = part.and_then(|part| part.strip_suffix('\''));
            part.unwrap_or_else(|| panic!("the case reads no line of the form {line}"))
        })
        .collect();
    assert!(!parts.is_empty(), "regenerate.sh composes no {variable}");
    format!("^({parts})$")
}

#[test]
fn both_patterns_regenerate_sh_composes_compile_and_match_a_name_of_their_lists() {
    let enums = "\"$out/layout_table.rs\" \"^($enums)$\"\n";
    for (variable, wrapped, name, other) in [
        (
            "vars",
            "\nvars_re=\"^($vars)$\"\n",
            "RTE_ETH_RX_OFFLOAD_CHECKSUM",
            "RTE_ETH_RX_OFFLOAD",
        ),
        (
            "enums",
            enums,
            "spdk_nvme_reservation_type",
            "spdk_nvme_reservation_types",
        ),
    ] {
        let pattern = Pattern::compile(&regenerate_pattern(variable, wrapped)).unwrap();
        assert!(pattern.full_match(name), "{variable} on {name}");
        assert!(!pattern.full_match(other), "{variable} on {other}");
    }
}

#[test]
fn every_committed_output_s_tables_are_the_program_s_tables_of_its_bindings() {
    let outputs = crate_dir().join("src/generated/outputs");
    let mut checked = 0;
    for output in fs::read_dir(outputs).unwrap() {
        let output = output.unwrap().path();
        let bindings = fs::read_to_string(output.join("bindings.rs")).unwrap();
        let enums = regenerate_pattern("enums", "\"^($enums)$\"\n");
        let (code, stderr, c, rust) = layout_at(&bindings, &enums, "layout.inc", "table");
        assert_eq!((code, stderr.as_str()), (0, ""), "{}", output.display());
        let committed = fs::read_to_string(output.join("layout.inc")).unwrap();
        assert!(
            c.as_deref() == Some(committed.as_str()),
            "{}",
            output.display()
        );
        let unformatted = |table: String| {
            let tokens: String = table.split(is_space).collect();
            tokens.replace(",)", ")")
        };
        let committed = fs::read_to_string(output.join("layout_table.rs")).unwrap();
        assert!(
            unformatted(rust.unwrap()) == unformatted(committed),
            "{}",
            output.display()
        );
        checked += 1;
    }
    assert!(checked > 0, "src/generated/outputs holds no output");
}

#[test]
fn both_programs_compile_as_regenerate_sh_compiles_them_and_hold_a_recorded_row_of_each_exit() {
    let dir = scratch("compiled");
    for (stem, rows) in [
        (
            "macro_closure",
            &["case-empty-allowlist", "case-kept", "locale-latin-1"][..],
        ),
        ("layout_table", &["layout-cycle", "layout-rules"][..]),
    ] {
        let binary = dir.join(stem);
        let script = fs::read_to_string(crate_dir().join("regenerate.sh")).unwrap();
        let line = format!("\nrustc --edition 2024 -o \"$work/{stem}\" native/{stem}.rs\n");
        assert!(
            script.contains(&line),
            "regenerate.sh compiles {stem} otherwise"
        );
        let built = Command::new(env!("SPDK_SYS_RUSTC"))
            .current_dir(crate_dir())
            .args(["--edition", "2024", "-o"])
            .arg(&binary)
            .arg(format!("native/{stem}.rs"))
            .output()
            .unwrap();
        let warnings = String::from_utf8_lossy(&built.stderr);
        assert!(
            built.status.success() && built.stderr.is_empty(),
            "{stem}: {warnings}"
        );
        for row in rows {
            let row = rows_dir().join(row);
            let problems = row_problems(&row, Some(&binary));
            assert!(problems.is_empty(), "{}: {problems:#?}", row.display());
        }
    }
    let layout = dir.join("layout_table");
    let run = |ahead: &str, c: &str, rust: &str| {
        let run = scratch("compiled-state");
        fs::copy(
            rows_dir().join("layout-rules/in/bindings"),
            run.join("bindings"),
        )
        .unwrap();
        let ran = Command::new("sh")
            .current_dir(&run)
            .args([
                "-c",
                &format!("{ahead}; exec \"$0\" bindings {c} {rust} '^(color|shade_.*)$'"),
            ])
            .arg(&layout)
            .output()
            .unwrap();
        let size = |name: &str| fs::metadata(run.join(name)).map(|file| file.len()).ok();
        let result = (
            ran.status
                .code()
                .or(ran.status.signal().map(|signal| -signal)),
            String::from_utf8(ran.stderr).unwrap(),
            size("c"),
            size("rust"),
        );
        fs::remove_dir_all(&run).unwrap();
        result
    };
    let full = fs::metadata(rows_dir().join("layout-rules/out/layout.inc"))
        .unwrap()
        .len();
    let too_large = "layout_table: cannot write the layout tables: File too large (os error 27)\n";
    let (code, stderr, c, rust) = run("trap '' XFSZ; ulimit -f 1", "c", "rust");
    assert_eq!((code, stderr.as_str(), rust), (Some(1), too_large, None));
    assert!(
        c.is_some_and(|len| len > 0 && len < full),
        "{c:?} of {full}"
    );
    let (code, stderr, _, rust) = run("trap '' XFSZ; ulimit -f 1", "/dev/null", "rust");
    assert_eq!((code, stderr.as_str()), (Some(1), too_large));
    assert!(rust.is_some_and(|len| len > 0 && len < full), "{rust:?}");
    let (code, stderr, c, rust) = run("ulimit -f 1", "c", "rust");
    assert_eq!((code, stderr.as_str(), rust), (Some(-25), "", None));
    assert!(
        c.is_some_and(|len| len > 0 && len < full),
        "{c:?} of {full}"
    );
    let (code, stderr, c, rust) = run("true", "c", "rust");
    assert_eq!((code, stderr.as_str(), c), (Some(0), "", Some(full)));
    assert!(rust.is_some_and(|len| len > full), "{rust:?}");
    let run = scratch("compiled-state");
    fs::write(run.join("all.h"), "#define WANT 1\n").unwrap();
    let closure = |ahead: &str| {
        let ran = Command::new("sh")
            .current_dir(&run)
            .args([
                "-c",
                &format!("{ahead}; exec \"$0\" all.h kept.h '^(WANT)$' cc -E -P -w -x c -"),
            ])
            .arg(dir.join("macro_closure"))
            .output()
            .unwrap();
        let kept = run.join("kept.h").exists();
        let _ = fs::remove_file(run.join("kept.h"));
        (
            ran.status.code(),
            String::from_utf8(ran.stderr).unwrap(),
            kept,
        )
    };
    let lost =
        "macro_closure: cannot wait for the preprocessor: No child processes (os error 10)\n";
    assert_eq!(closure("trap '' CHLD"), (Some(1), lost.to_string(), false));
    assert_eq!(closure("true"), (Some(0), String::new(), true));
    fs::remove_dir_all(&run).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}
