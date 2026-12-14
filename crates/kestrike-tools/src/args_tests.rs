use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, any, unrecognized};
use crate::text::{Text, text};

fn given(value: &Text) -> Result<(), String> {
    if value.is_empty() {
        return Err("a value".to_owned());
    }
    Ok(())
}

fn positive(value: &Text) -> Result<(), String> {
    let digits = value
        .to_str()
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()));
    match digits {
        Some(digits) if digits.trim_start_matches('0').is_empty() => {
            Err("a positive integer".to_owned())
        }
        Some(_) => Ok(()),
        None => Err("a positive integer".to_owned()),
    }
}

const fn value(name: &'static [&'static str], check: fn(&Text) -> Result<(), String>) -> Opt {
    Opt {
        names: name,
        kind: Kind::Value {
            required: false,
            check,
        },
    }
}

const OPTIONS: [Opt; 8] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    value(&["--base"], given),
    value(&["--head"], given),
    value(&["--max-mutants"], positive),
    value(&["--shard"], any),
    value(&["--tests"], any),
    value(&["--artifacts"], given),
    value(&["--cargo"], given),
];

fn parsed(args: &[OsString]) -> Parsed {
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Refuse,
        &OPTIONS,
    );
    reader.parse(args)
}

fn read(args: &[&str]) -> Parsed {
    parsed(&args.iter().map(OsString::from).collect::<Vec<_>>())
}

fn run(values: &[(usize, &'static str)]) -> Vec<Option<&'static OsStr>> {
    let mut given = vec![None; OPTIONS.len()];
    for &(index, value) in values {
        given[index] = Some(OsStr::new(value));
    }
    given
}

enum Outcome {
    Run(Vec<Option<&'static OsStr>>),
    Refused(Parsed),
    Help,
}

fn refused(message: &str) -> Parsed {
    Parsed::Refused {
        code: 2,
        text: format!("usage: tool [options]\ntool: error: {message}\n"),
    }
}

const PARSER: &str = "def given(v):\n    if not v: raise argparse.ArgumentTypeError('a value')\n    return v\n\
    def positive(v):\n    if not (v.isascii() and v.isdigit()) or int(v) == 0: \
    raise argparse.ArgumentTypeError('a positive integer')\n    return int(v)\n\
    p = argparse.ArgumentParser(prog='tool', allow_abbrev=False); \
    p.add_argument('--base', type=given); p.add_argument('--head', type=given); \
    p.add_argument('--max-mutants', type=positive); p.add_argument('--shard'); p.add_argument('--tests'); \
    p.add_argument('--artifacts', type=given); p.add_argument('--cargo', type=given)";

/// Each row's first field is the result of `PARSER` on Python 3.12.3. Python 3.9.25 gives another result
/// on the rows with a value `--` after `=`, which it reads as the empty list `[]` without a call of the
/// option's type, and on the rows with `-h=`, where it raises `IndexError`.
#[test]
fn long_options_without_prefixes_keep_the_last_value_and_check_each_occurrence() {
    #[rustfmt::skip]
    let rows: &[(&str, &[&str], Outcome)] = &[
        ("{'base': 'b', 'head': 'h', 'max_mutants': 3, 'shard': '0/2', 'tests': '-x y', 'artifacts': 'a', 'cargo': 'c'}",
         &["--base", "b", "--head=h", "--max-mutants", "3", "--shard", "0/2", "--tests", "-x y", "--artifacts", "a", "--cargo", "c"],
         Outcome::Run(run(&[(1, "b"), (2, "h"), (3, "3"), (4, "0/2"), (5, "-x y"), (6, "a"), (7, "c")]))),
        ("{'base': 'b'}", &["--base", "a", "--base", "b"], Outcome::Run(run(&[(1, "b")]))),
        ("{'max_mutants': 7}", &["--max-mutants", "5", "--max-mutants", "7"], Outcome::Run(run(&[(3, "7")]))),
        ("{'base': '--'}", &["--base=--"], Outcome::Run(run(&[(1, "--")]))),
        ("{'base': 'b'}", &["--base=--", "--base", "b"], Outcome::Run(run(&[(1, "b")]))),
        ("{'shard': '--'}", &["--shard=--"], Outcome::Run(run(&[(4, "--")]))),
        ("{'shard': '-5'}", &["--shard=1/2", "--shard", "-5"], Outcome::Run(run(&[(4, "-5")]))),
        ("argument --base: a value", &["--base=", "--base", "b"], Outcome::Refused(refused("argument --base: a value"))),
        ("argument --base: a value", &["--base", "b", "--base="], Outcome::Refused(refused("argument --base: a value"))),
        ("argument --max-mutants: a positive integer", &["--max-mutants", "0", "--max-mutants", "3"], Outcome::Refused(refused("argument --max-mutants: a positive integer"))),
        ("argument --max-mutants: a positive integer", &["--max-mutants", "3", "--max-mutants", "x"], Outcome::Refused(refused("argument --max-mutants: a positive integer"))),
        ("argument --max-mutants: a positive integer", &["--max-mutants", "-1"], Outcome::Refused(refused("argument --max-mutants: a positive integer"))),
        ("unrecognized arguments: --bas b", &["--bas", "b"], Outcome::Refused(refused("unrecognized arguments: --bas b"))),
        ("unrecognized arguments: --he h", &["--he", "h"], Outcome::Refused(refused("unrecognized arguments: --he h"))),
        ("unrecognized arguments: --b=x", &["--b=x"], Outcome::Refused(refused("unrecognized arguments: --b=x"))),
        ("unrecognized arguments: x", &["--base", "b", "x"], Outcome::Refused(refused("unrecognized arguments: x"))),
        ("argument --base: expected one argument", &["--base"], Outcome::Refused(refused("argument --base: expected one argument"))),
        ("argument --base: expected one argument", &["--base", "--head", "h"], Outcome::Refused(refused("argument --base: expected one argument"))),
        ("argument --tests: expected one argument", &["--tests", "--"], Outcome::Refused(refused("argument --tests: expected one argument"))),
        ("argument --cargo: expected one argument", &["--cargo", "a b", "--cargo", "-c"], Outcome::Refused(refused("argument --cargo: expected one argument"))),
        ("argument --max-mutants: a positive integer", &["--max-mutants=--"], Outcome::Refused(refused("argument --max-mutants: a positive integer"))),
        ("{'shard': '-.5'}", &["--shard", "-.5"], Outcome::Run(run(&[(4, "-.5")]))),
        ("argument --max-mutants: a positive integer", &["--max-mutants", "0", "-h"], Outcome::Refused(refused("argument --max-mutants: a positive integer"))),
        ("argument --max-mutants: a positive integer", &["--max-mutants", "0", "--base"], Outcome::Refused(refused("argument --max-mutants: a positive integer"))),
        ("argument -h/--help: ignored explicit argument ''", &["-h="], Outcome::Refused(refused("argument -h/--help: ignored explicit argument ''"))),
        ("argument -h/--help: ignored explicit argument ''", &["--help="], Outcome::Refused(refused("argument -h/--help: ignored explicit argument ''"))),
        ("argument -h/--help: ignored explicit argument ''", &["--base", "b", "-h="], Outcome::Refused(refused("argument -h/--help: ignored explicit argument ''"))),
        ("help", &["-hh"], Outcome::Help),
        ("help", &["-h"], Outcome::Help),
        ("help", &["--help"], Outcome::Help),
    ];
    for (python, args, expected) in rows {
        let found = read(args);
        match (expected, &found) {
            (Outcome::Run(given), Parsed::Run(values)) => {
                for (option, given) in OPTIONS.iter().zip(given) {
                    assert_eq!(
                        values.get(option.names[0]),
                        *given,
                        "{PARSER}; p.parse_args({args:?}) gives {python}"
                    );
                }
            }
            (Outcome::Refused(refusal), _) => {
                assert_eq!(
                    &found, refusal,
                    "{PARSER}; p.parse_args({args:?}) exits 2: {python}"
                )
            }
            (Outcome::Help, Parsed::Help(text)) => assert_eq!(text, "help\n"),
            _ => panic!("{PARSER}; p.parse_args({args:?}) gives {python}, not {found:?}"),
        }
    }
}

/// Each row's last field tells whether `PARSER` on Python 3.9.25 takes the argument as the value of
/// `--shard`, where it prints the value, or exits 2 with `argument --shard: expected one argument`. The
/// argument reaches the parser as the bytes of one command-line argument under `LC_ALL=C.UTF-8`:
/// `python3 -I -B -c "$RECORD" --shard "$ARG"`, where `RECORD` is `import argparse`, a line feed,
/// `PARSER` and `; print(ascii(p.parse_args().shard))`.
#[test]
fn a_negative_number_takes_the_decimal_digits_of_unicode_13() {
    use std::os::unix::ffi::OsStrExt;
    #[rustfmt::skip]
    let rows: &[(&str, &[u8], bool)] = &[
        ("an Arabic-Indic digit", "-\u{665}".as_bytes(), true),
        ("digits around a point", "-\u{665}.\u{665}".as_bytes(), true),
        ("a point before a digit", "-.\u{665}".as_bytes(), true),
        ("a point after a digit", "-\u{665}.".as_bytes(), false),
        ("two points", "-\u{665}.\u{665}.\u{665}".as_bytes(), false),
        ("ASCII, Arabic-Indic and Devanagari digits", "-1\u{665}\u{967}".as_bytes(), true),
        ("an ASCII digit after the point", "-\u{665}.5".as_bytes(), true),
        ("an ASCII digit before the point", "-1.\u{665}".as_bytes(), true),
        ("a fullwidth digit", "-\u{ff15}".as_bytes(), true),
        ("a mathematical bold digit", "-\u{1d7ce}".as_bytes(), true),
        ("a digit assigned after Unicode 13.0", "-\u{16ac1}".as_bytes(), false),
        ("an ASCII digit and a digit assigned after Unicode 13.0", "-1\u{16ac1}".as_bytes(), false),
        ("a digit assigned after Unicode 13.0 before the point", "-\u{16ac1}.5".as_bytes(), false),
        ("a digit assigned after Unicode 13.0 after the point", "-5.\u{16ac1}".as_bytes(), false),
        ("a superscript two", "-\u{b2}".as_bytes(), false),
        ("a final newline", "-\u{665}\n".as_bytes(), true),
        ("a final newline after a fraction", "-.\u{665}\n".as_bytes(), true),
        ("two final newlines", "-\u{665}\n\n".as_bytes(), false),
        ("a final carriage return", "-\u{665}\r".as_bytes(), false),
        ("a byte that is no UTF-8", b"-\xff", false),
        ("an ASCII digit and a byte that is no UTF-8", b"-5\xff", false),
        ("the first byte of an Arabic-Indic digit", b"-\xd9", false),
        ("an Arabic-Indic digit and a byte that is no UTF-8", b"-\xd9\xa5\xff", false),
        ("the UTF-8 form of a surrogate", b"-\xed\xa0\x80", false),
        ("an ASCII digit", b"-5", true),
        ("two hyphens and an ASCII digit", b"--5", false),
    ];
    for (name, bytes, value) in rows {
        let arg = OsStr::from_bytes(bytes);
        let found = parsed(&[OsString::from("--shard"), arg.to_owned()]);
        if *value {
            let Parsed::Run(values) = found else {
                panic!("{name}: {PARSER}; --shard {arg:?} gives the value, not {found:?}");
            };
            assert_eq!(values.get("--shard"), Some(arg), "{name}");
        } else {
            let option = refused("argument --shard: expected one argument");
            assert_eq!(found, option, "{name}: {PARSER}; --shard {arg:?} exits 2");
        }
    }
}

/// `PARSER` on Python 3.9.25 gives `p.parse_args(['--shard', '-' + chr(c)])` the value for 651 of the code
/// points `c` from U+0000 to U+10FFFF: the space, which makes any argument a value, and the 650 decimal
/// digits of Unicode 13.0, in 65 runs of ten. Each run's zero below is a `c` of those with
/// `int(chr(c)) == 0`.
#[test]
fn a_hyphen_and_one_code_point_is_a_value_for_the_space_and_the_digits_of_unicode_13() {
    #[rustfmt::skip]
    let zeros: [u32; 65] = [
        0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
        0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
        0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x16a60, 0x16b50,
        0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e950, 0x1fbf0,
    ];
    let reader = Reader::new("tool", "usage", "help\n", Prefixes::Refuse, &[HELP]);
    let value = |c: &char| reader.reads(OsStr::new(&format!("-{c}"))) == Ok(Reads::Value);
    let values: Vec<u32> = ('\0'..=char::MAX).filter(value).map(u32::from).collect();
    let digits = zeros.iter().flat_map(|zero| *zero..zero + 10);
    let expected: Vec<u32> = std::iter::once(0x20).chain(digits).collect();
    assert_eq!(values, expected);
}

#[test]
fn every_name_of_a_row_selects_its_value() {
    const NAMED: [Opt; 2] = [
        Opt {
            names: &["-h", "--help"],
            kind: Kind::Help,
        },
        value(&["--out", "--output"], given),
    ];
    let parser = "p = argparse.ArgumentParser(prog='tool', allow_abbrev=False); \
        p.add_argument('--out', '--output', type=given)";
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Refuse,
        &NAMED,
    );
    for args in [
        ["--output", "a", "--out", "b"],
        ["--out", "a", "--output", "b"],
    ] {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let Parsed::Run(values) = reader.parse(&args) else {
            panic!("{parser}; p.parse_args({args:?}) gives Namespace(out='b')");
        };
        for name in ["--out", "--output"] {
            assert_eq!(
                values.get(name),
                Some(OsStr::new("b")),
                "{parser}; p.parse_args({args:?}) gives Namespace(out='b')"
            );
        }
        assert_eq!(values.get("--help"), None);
    }
    let Parsed::Run(values) = reader.parse(&[]) else {
        panic!("{parser}; p.parse_args([]) gives Namespace(out=None)");
    };
    assert_eq!(values.get("--output"), None);
}

#[test]
#[should_panic(expected = "the option table names --missing")]
fn a_name_no_row_lists_panics() {
    let Parsed::Run(values) = read(&[]) else {
        panic!("{PARSER}; p.parse_args([]) runs");
    };
    values.get("--missing");
}

const HELP: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};

fn table(options: &[Opt]) {
    Reader::new("tool", "usage", "help\n", Prefixes::Select, options);
}

#[test]
#[should_panic(expected = "each option has a name")]
fn a_row_without_a_name_is_refused() {
    table(&[HELP, value(&[], any)]);
}

#[test]
#[should_panic(expected = "the option name base starts with a dash")]
fn a_name_without_a_dash_is_refused() {
    table(&[HELP, value(&["base"], any)]);
}

#[test]
#[should_panic(expected = "the option name - starts with a dash")]
fn a_one_byte_name_is_refused() {
    table(&[HELP, value(&["-"], any)]);
}

#[test]
#[should_panic(expected = "the option name -- starts with a dash and differs from --")]
fn the_name_double_dash_is_refused() {
    table(&[HELP, value(&["--"], any)]);
}

#[test]
#[should_panic(expected = "the option name --base appears once")]
fn a_repeated_name_is_refused() {
    table(&[HELP, value(&["--base"], any), value(&["--base"], any)]);
}

/// Python 3.9.25's `argparse` with `add_help=False`, the positional `runbook` and `--dry-run` gives
/// these errors in priority order: it reports a missing `runbook` first; otherwise it reports `-h`
/// and `--help` before `--` as unrecognized arguments. After `--`, `argparse` accepts either help
/// name as `runbook`.
#[test]
fn a_table_without_a_help_row_reads_the_help_names_as_unrecognized_arguments() {
    const DRY: Opt = Opt {
        names: &["--dry-run"],
        kind: Kind::Flag,
    };
    let table = [POSITIONAL, DRY];
    for (args, message) in [
        (&["a", "-h"][..], "unrecognized arguments: -h"),
        (&["-h", "a"], "unrecognized arguments: -h"),
        (&["a", "--help"], "unrecognized arguments: --help"),
        (&["a", "--dry-run", "-h"], "unrecognized arguments: -h"),
        (&["a", "-h", "--help"], "unrecognized arguments: -h --help"),
        (&["-h"], "the following arguments are required: runbook"),
        (&["--help"], "the following arguments are required: runbook"),
        (
            &["--dry-run", "-h"],
            "the following arguments are required: runbook",
        ),
    ] {
        assert_eq!(positional(&table, args), refused(message), "{args:?}");
    }
    for (args, runbook) in [(&["--", "-h"][..], "-h"), (&["--", "--help"], "--help")] {
        let parsed = positional(&table, args);
        assert_eq!(
            taken(&parsed, "runbook"),
            Some(OsString::from(runbook)),
            "{args:?}"
        );
    }
}

#[test]
#[should_panic(expected = "the table holds at most one help row")]
fn a_table_with_two_help_rows_is_refused() {
    table(&[
        HELP,
        Opt {
            names: &["--usage"],
            kind: Kind::Help,
        },
    ]);
}

#[test]
#[should_panic(expected = "the help row holds the one short name, -h; -b breaks it")]
fn a_short_name_other_than_h_is_refused() {
    table(&[HELP, value(&["-b", "--base"], any)]);
}

#[test]
#[should_panic(expected = "the help row holds the one short name, -h; -x breaks it")]
fn a_short_name_other_than_h_on_the_help_row_is_refused() {
    table(&[Opt {
        names: &["-x", "--help"],
        kind: Kind::Help,
    }]);
}

const REPEATED: [Opt; 3] = [
    HELP,
    value(&["--base"], given),
    Opt {
        names: &["--plant"],
        kind: Kind::Repeated { check: given },
    },
];

fn repeated(args: &[&str]) -> Parsed {
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Refuse,
        &REPEATED,
    );
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    reader.parse(&args)
}

/// `p.add_argument('--plant', action='append', default=[], type=given)` keeps each value in order, a repeat
/// included, in both forms; each value meets the check; `get` reads the last. An option of one value
/// given twice keeps the last alone.
#[test]
fn a_repeated_option_keeps_every_occurrence_in_order() {
    let Parsed::Run(values) = repeated(&[
        "--plant",
        "b",
        "--base",
        "w",
        "--plant=a",
        "--plant",
        "b",
        "--base",
        "x",
        "--plant",
        "c",
    ]) else {
        panic!("the arguments read");
    };
    let all: Vec<&OsStr> = values
        .all("--plant")
        .iter()
        .map(OsString::as_os_str)
        .collect();
    assert_eq!(all, ["b", "a", "b", "c"].map(OsStr::new));
    assert_eq!(values.get("--plant"), Some(OsStr::new("c")));
    let all: Vec<&OsStr> = values
        .all("--base")
        .iter()
        .map(OsString::as_os_str)
        .collect();
    assert_eq!(all, [OsStr::new("x")]);
    let Parsed::Run(none) = repeated(&[]) else {
        panic!("no argument reads");
    };
    assert!(none.all("--plant").is_empty());
    assert_eq!(
        repeated(&["--plant", "a", "--plant="]),
        refused("argument --plant: a value")
    );
    assert_eq!(
        repeated(&["--plant=", "--plant", "a"]),
        refused("argument --plant: a value")
    );
    assert_eq!(
        repeated(&["--plant"]),
        refused("argument --plant: expected one argument")
    );
}

const KINDS: [Opt; 4] = [
    HELP,
    value(&["--base"], any),
    Opt {
        names: &["--plant"],
        kind: Kind::Many {
            required: true,
            check: any,
        },
    },
    Opt {
        names: &["--quiet"],
        kind: Kind::Flag,
    },
];

fn kinds(args: &[&str]) -> Parsed {
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Select,
        &KINDS,
    );
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    reader.parse(args.as_slice())
}

/// `--plant` is `nargs="+"` with `action="append"` and `required=True`, `--quiet` is
/// `action="store_true"`. A value after `=` is that value, `--` included, where Python 3.9.25 reads
/// `--plant=--` as no value and Python 3.12.3 as `--`.
#[test]
fn a_flag_takes_no_value_and_a_many_option_takes_each_value_up_to_the_next_option() {
    #[rustfmt::skip]
    type Row<'a> = (&'a [&'a str], Result<(&'a [&'a str], bool), &'a str>);
    let rows: &[Row] = &[
        (&["--plant", "a"], Ok((&["a"], false))),
        (
            &["--plant", "a", "b", "--base", "x"],
            Ok((&["a", "b"], false)),
        ),
        (&["--plant=a", "b"], Err("unrecognized arguments: b")),
        (
            &["--plant", "a", "--plant", "b", "c"],
            Ok((&["a", "b", "c"], false)),
        ),
        (
            &["--plant"],
            Err("argument --plant: expected at least one argument"),
        ),
        (
            &["--plant", "--base", "x"],
            Err("argument --plant: expected at least one argument"),
        ),
        (
            &["--plant", "--", "a"],
            Err("argument --plant: expected at least one argument"),
        ),
        (
            &["--plant", "a", "--", "b"],
            Err("unrecognized arguments: -- b"),
        ),
        (
            &["--plant", "-", "-1", "-.5", "a b"],
            Ok((&["-", "-1", "-.5", "a b"], false)),
        ),
        (
            &["--plant", "-x"],
            Err("argument --plant: expected at least one argument"),
        ),
        (&[], Err("the following arguments are required: --plant")),
        (
            &["--base", "x"],
            Err("the following arguments are required: --plant"),
        ),
        (&["--plant", "a", "--quiet"], Ok((&["a"], true))),
        (&["--plant", "a", "--quiet", "--quiet"], Ok((&["a"], true))),
        (
            &["--plant", "a", "--quiet=x"],
            Err("argument --quiet: ignored explicit argument 'x'"),
        ),
        (
            &["--plant", "a", "--quiet="],
            Err("argument --quiet: ignored explicit argument ''"),
        ),
        (&["--plant=", "a"], Err("unrecognized arguments: a")),
        (&["--plant=--"], Ok((&["--"], false))),
    ];
    for (args, expected) in rows {
        let found = kinds(args);
        match expected {
            Ok((plants, quiet)) => {
                let Parsed::Run(values) = found else {
                    panic!("{args:?} reads, not {found:?}");
                };
                let all: Vec<&OsStr> = values
                    .all("--plant")
                    .iter()
                    .map(OsString::as_os_str)
                    .collect();
                assert_eq!(
                    all,
                    plants.iter().map(OsStr::new).collect::<Vec<_>>(),
                    "{args:?}"
                );
                assert_eq!(values.flag("--quiet"), *quiet, "{args:?}");
            }
            Err(message) => assert_eq!(found, refused(message), "{args:?}"),
        }
    }
}

/// `p.add_argument('--plant', nargs='+', action='append', required=True, type=given)` refuses the first
/// value its type refuses, in either form, with the type's message.
#[test]
fn a_many_option_checks_each_value() {
    const CHECKED: [Opt; 2] = [
        HELP,
        Opt {
            names: &["--plant"],
            kind: Kind::Many {
                required: true,
                check: given,
            },
        },
    ];
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Select,
        &CHECKED,
    );
    for args in [
        &["--plant", "a", ""][..],
        &["--plant", "", "a"],
        &["--plant="],
    ] {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        assert_eq!(
            reader.parse(&args),
            refused("argument --plant: a value"),
            "{args:?}"
        );
    }
}

/// `p.add_argument('--plant', nargs='+', action='append', type=given)` reads a command line without the
/// option, where `plant` is `None`, and asks for at least one value where the option stands.
#[test]
fn a_many_option_that_is_not_required_may_be_left_out() {
    const OPTIONAL: [Opt; 2] = [
        HELP,
        Opt {
            names: &["--plant"],
            kind: Kind::Many {
                required: false,
                check: given,
            },
        },
    ];
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Select,
        &OPTIONAL,
    );
    let read = |args: &[&str]| {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        reader.parse(&args)
    };
    let Parsed::Run(values) = read(&[]) else {
        panic!("a command line without --plant reads");
    };
    assert!(values.all("--plant").is_empty());
    assert_eq!(values.get("--plant"), None);
    let Parsed::Run(values) = read(&["--plant", "a", "b"]) else {
        panic!("--plant a b reads");
    };
    assert_eq!(values.all("--plant"), ["a", "b"].map(OsString::from));
    assert_eq!(
        read(&["--plant"]),
        refused("argument --plant: expected at least one argument")
    );
    assert_eq!(
        read(&["--plant", "a", ""]),
        refused("argument --plant: a value")
    );
}

/// `parse_known` returns the leftover arguments in command-line order beside the values, and
/// `parse` refuses the same leftovers with the text of [`unrecognized`] after the missing-option
/// check.
#[test]
fn parse_known_keeps_the_leftovers_in_order_and_parse_refuses_them() {
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Refuse,
        &OPTIONS,
    );
    let args: Vec<OsString> = ["x", "--base", "b", "--nope", "y", "--head=h", "-z"]
        .iter()
        .map(OsString::from)
        .collect();
    let Parsed::Run((values, extras)) = reader.parse_known(&args) else {
        panic!("the reader takes the values")
    };
    assert_eq!(values.get("--base"), Some(OsStr::new("b")));
    assert_eq!(values.get("--head"), Some(OsStr::new("h")));
    let expected: Vec<OsString> = ["x", "--nope", "y", "-z"]
        .iter()
        .map(OsString::from)
        .collect();
    assert_eq!(extras, expected);
    assert_eq!(reader.parse(&args), refused(&unrecognized(&expected)));
}

/// `reads` sorts one argument as `parse` does: a value, an option of a row, an unknown option, or
/// the refusal of an ambiguous prefix.
#[test]
fn reads_sorts_an_argument_as_parse_does() {
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Select,
        &OPTIONS,
    );
    for (arg, expected) in [
        ("--", Ok(Reads::End)),
        ("x", Ok(Reads::Value)),
        ("-", Ok(Reads::Value)),
        ("-1", Ok(Reads::Value)),
        ("-a b", Ok(Reads::Value)),
        ("--base", Ok(Reads::Option)),
        ("--ba=x", Ok(Reads::Option)),
        ("-hx=y", Ok(Reads::Option)),
        ("--nope", Ok(Reads::Unknown)),
        (
            "--=x",
            Err(
                "ambiguous option: --=x could match --help, --base, --head, --max-mutants, \
                 --shard, --tests, --artifacts, --cargo"
                    .to_owned(),
            ),
        ),
    ] {
        assert_eq!(reader.reads(OsStr::new(arg)), expected, "{arg}");
    }
}

/// The rows' texts after `error: ` were recorded from Python 3.9's `argparse` with a required subparser
/// action `command` holding `check` and `run --work WORK [--row ROW]...`; the usage lines and program
/// names are this reader's own.
#[test]
fn a_command_word_selects_its_reader_as_argparse_reads_subparsers() {
    use crate::args::{Commands, Word};
    const CHECK: [Opt; 1] = [Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    }];
    const RUN: [Opt; 3] = [
        Opt {
            names: &["-h", "--help"],
            kind: Kind::Help,
        },
        Opt {
            names: &["--work"],
            kind: Kind::Value {
                required: true,
                check: any,
            },
        },
        Opt {
            names: &["--row"],
            kind: Kind::Repeated { check: any },
        },
    ];
    let words = [
        Word {
            word: "check",
            reader: Reader::new(
                "t check",
                "usage: t check",
                "check help",
                Prefixes::Select,
                &CHECK,
            ),
        },
        Word {
            word: "run",
            reader: Reader::new("t run", "usage: t run", "run help", Prefixes::Select, &RUN),
        },
    ];
    let commands = Commands::new("t", "usage: t", "top help", &words);
    let parse = |line: &str| {
        let args: Vec<OsString> = line.split_whitespace().map(OsString::from).collect();
        commands.parse(&args)
    };
    let refused = |prefix: &str, message: &str| Parsed::<()>::Refused {
        code: 2,
        text: format!("usage: {prefix}\n{prefix}: error: {message}\n"),
    };
    let rows = [
        (
            "",
            refused("t", "the following arguments are required: command"),
        ),
        (
            "bogus",
            refused(
                "t",
                "argument command: invalid choice: 'bogus' (choose from 'check', 'run')",
            ),
        ),
        (
            "bogus -h",
            refused(
                "t",
                "argument command: invalid choice: 'bogus' (choose from 'check', 'run')",
            ),
        ),
        (
            "--",
            refused("t", "the following arguments are required: command"),
        ),
        (
            "-x --",
            refused("t", "the following arguments are required: command"),
        ),
        (
            "-- check",
            refused(
                "t",
                "argument command: invalid choice: '--' (choose from 'check', 'run')",
            ),
        ),
        (
            "-1 check",
            refused(
                "t",
                "argument command: invalid choice: '-1' (choose from 'check', 'run')",
            ),
        ),
        (
            "--work x check",
            refused(
                "t",
                "argument command: invalid choice: 'x' (choose from 'check', 'run')",
            ),
        ),
        ("check extra", refused("t", "unrecognized arguments: extra")),
        (
            "--work=x check",
            refused("t", "unrecognized arguments: --work=x"),
        ),
        ("-x check", refused("t", "unrecognized arguments: -x")),
        ("check -- x", refused("t", "unrecognized arguments: -- x")),
        (
            "run --work d x y",
            refused("t", "unrecognized arguments: x y"),
        ),
        (
            "run --work d -x",
            refused("t", "unrecognized arguments: -x"),
        ),
        (
            "run",
            refused("t run", "the following arguments are required: --work"),
        ),
        (
            "run -x",
            refused("t run", "the following arguments are required: --work"),
        ),
        (
            "-x run",
            refused("t run", "the following arguments are required: --work"),
        ),
        (
            "run --work",
            refused("t run", "argument --work: expected one argument"),
        ),
        (
            "run --work d --row",
            refused("t run", "argument --row: expected one argument"),
        ),
        ("--he", Parsed::Help("top help".to_owned())),
        ("-x -h check", Parsed::Help("top help".to_owned())),
        ("check -h x", Parsed::Help("check help".to_owned())),
        ("run -h", Parsed::Help("run help".to_owned())),
    ];
    for (line, expected) in rows {
        let parsed = parse(line).map(|_| ());
        assert_eq!(parsed, expected, "{line:?}");
    }
    let choice = "argument command: invalid choice: '-\u{661}' (choose from 'check', 'run')";
    for rest in ["", " -h", " check -h", " run"] {
        let line = format!("-\u{661}{rest}");
        assert_eq!(parse(&line).map(|_| ()), refused("t", choice), "{line:?}");
    }
    let Parsed::Run((index, values)) = parse("run --wo d --ro a --row b") else {
        panic!("a run parses");
    };
    assert_eq!(index, 1);
    assert_eq!(values.get("--work"), Some(OsStr::new("d")));
    assert_eq!(
        values.all("--row"),
        [OsString::from("a"), OsString::from("b")]
    );
    let Parsed::Run((index, _)) = parse("check") else {
        panic!("a check parses");
    };
    assert_eq!(index, 0);
    let Parsed::Run((_, values)) = parse("run --work=-- --row=--") else {
        panic!("an attached -- is a value");
    };
    assert_eq!(values.get("--work"), Some(OsStr::new("--")));
    assert_eq!(values.all("--row"), [OsString::from("--")]);
}

#[cfg(target_os = "linux")]
#[test]
fn an_integer_is_read_as_python_3_9_reads_a_text_and_refused_with_the_texts_repr() {
    use std::os::unix::ffi::OsStrExt;

    use crate::args::{integer, integer_check};

    let most = format!("{}1", "0".repeat(4299));
    let ones = "1".repeat(4300);
    let read: [(&str, &str); 14] = [
        ("4000", "4000"),
        ("+7", "7"),
        ("-1", "-1"),
        ("-0", "0"),
        (" 42 ", "42"),
        ("\t9\n", "9"),
        ("4_000", "4000"),
        ("007", "7"),
        ("\u{664}", "4"),
        (" +\u{664}_000 ", "4000"),
        ("-\u{665}", "-5"),
        ("\u{661}", "1"),
        ("\u{967}", "1"),
        (&most, "1"),
    ];
    for (text, expected) in read {
        let text = Text::from(text);
        assert_eq!(
            integer(&text).map(|value| value.to_string()),
            Ok(expected.to_owned()),
            "{text:?}"
        );
        assert_eq!(integer_check(&text), Ok(()), "{text:?}");
    }
    assert_eq!(
        integer(&Text::from(ones.as_str())).map(|value| value.to_string()),
        Ok(ones.clone())
    );
    let over = format!("0{most}");
    let refused: [(&str, &str); 13] = [
        ("", "''"),
        ("x", "'x'"),
        ("1x", "'1x'"),
        ("\u{664}x", "'\u{664}x'"),
        ("--", "'--'"),
        ("1__0", "'1__0'"),
        ("_1", "'_1'"),
        ("1_", "'1_'"),
        ("+ 1", "'+ 1'"),
        ("1.0", "'1.0'"),
        ("\u{378}", "'\u{378}'"),
        ("\u{16ac1}", "'\u{16ac1}'"),
        (&over, &format!("'{over}'")),
    ];
    for (text, repr) in refused {
        let text = Text::from(text);
        let sentence = Err(format!("invalid int value: {repr}"));
        assert_eq!(
            integer(&text).map(|value| value.to_string()),
            sentence,
            "{text:?}"
        );
        assert_eq!(integer_check(&text), sentence.map(drop), "{text:?}");
    }
    let bytes = Text::from_os(OsStr::from_bytes(b"1\xff"));
    assert_eq!(
        integer(&bytes).map(|value| value.to_string()),
        Err("invalid int value: '1\\udcff'".to_owned())
    );
}

const POSITIONAL: Opt = Opt {
    names: &["runbook"],
    kind: Kind::Positional,
};

const INPUTS: Opt = Opt {
    names: &["--inputs"],
    kind: Kind::Value {
        required: true,
        check: any,
    },
};

fn positional(table: &[Opt], args: &[&str]) -> Parsed {
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Select,
        table,
    );
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    reader.parse(&args)
}

fn taken(parsed: &Parsed, name: &str) -> Option<OsString> {
    match parsed {
        Parsed::Run(values) => values.get(name).map(OsStr::to_os_string),
        _ => None,
    }
}

/// Python 3.9's `argparse` with `-h` and the positional `runbook` supplies each row's value or the
/// text behind `error: `; the usage line is this reader's own.
#[test]
fn a_positional_row_takes_the_value_argparse_gives_it() {
    let table = [HELP, POSITIONAL];
    for (args, value) in [
        (&["--", "a"][..], "a"),
        (&["--", "-x"], "-x"),
        (&["-1"], "-1"),
        (&["-"], "-"),
        (&[""], ""),
        (&["a", "--"], "a"),
        (&["--", "--"], "--"),
    ] {
        let parsed = positional(&table, args);
        assert_eq!(
            taken(&parsed, "runbook"),
            Some(OsString::from(value)),
            "{args:?}"
        );
    }
    for (args, message) in [
        (&[][..], "the following arguments are required: runbook"),
        (&["--"], "the following arguments are required: runbook"),
        (&["-x"], "the following arguments are required: runbook"),
        (&["a", "b"], "unrecognized arguments: b"),
        (&["a", "b", "--"], "unrecognized arguments: b --"),
        (&["a", "--", "b"], "unrecognized arguments: b"),
        (&["-x", "a"], "unrecognized arguments: -x"),
        (&["--x", "--", "a"], "unrecognized arguments: --x"),
        (&["--record", "x"], "unrecognized arguments: --record"),
    ] {
        assert_eq!(positional(&table, args), refused(message), "{args:?}");
    }
    for args in [["-h", "a"], ["a", "-h"]] {
        assert_eq!(positional(&table, &args), Parsed::Help("help\n".to_owned()));
    }
}

#[test]
fn a_table_of_options_alone_refuses_the_value_and_its_double_dash() {
    assert_eq!(
        positional(&[HELP], &["a", "--"]),
        refused("unrecognized arguments: a --")
    );
    assert_eq!(
        taken(&positional(&[HELP, POSITIONAL], &["a", "--"]), "runbook"),
        Some(OsString::from("a"))
    );
}

/// Python 3.9's `argparse` names the empty required rows in the order the parser added them, a
/// positional by its name.
#[test]
fn a_missing_positional_joins_the_missing_options_at_its_place_in_the_table() {
    let first = [HELP, POSITIONAL, INPUTS];
    let last = [HELP, INPUTS, POSITIONAL];
    let missing = |names: &str| refused(&format!("the following arguments are required: {names}"));
    assert_eq!(positional(&first, &[]), missing("runbook, --inputs"));
    assert_eq!(positional(&last, &[]), missing("--inputs, runbook"));
    assert_eq!(positional(&first, &["a"]), missing("--inputs"));
    assert_eq!(positional(&last, &["--inputs", "i"]), missing("runbook"));
    for (table, args) in [
        (&first[..], &["--inputs", "i", "--", "a"][..]),
        (&last[..], &["a", "--inputs", "i"]),
    ] {
        let parsed = positional(table, args);
        assert_eq!(
            taken(&parsed, "runbook"),
            Some(OsString::from("a")),
            "{args:?}"
        );
        assert_eq!(
            taken(&parsed, "--inputs"),
            Some(OsString::from("i")),
            "{args:?}"
        );
    }
}

/// The non-ASCII digit is U+16AC1, a decimal digit that Unicode assigned after 13.0: a hyphen ahead of
/// it reads as an unknown option and leaves the positional row empty, as Python 3.9's `argparse`
/// leaves it.
#[test]
fn a_hyphen_ahead_of_a_non_ascii_digit_leaves_the_positional_empty() {
    assert_eq!(
        positional(&[HELP, POSITIONAL], &["-\u{16ac1}"]),
        refused("the following arguments are required: runbook")
    );
}

/// A hyphen ahead of a decimal digit of Unicode 13.0 outside ASCII is the positional's value, whole or
/// behind a point. Python 3.9's `argparse` with `-h` and the positional `runbook` supplies each row.
#[test]
fn a_hyphen_ahead_of_a_digit_of_unicode_13_is_the_positional_s_value() {
    let table = [HELP, POSITIONAL];
    for value in ["-\u{661}", "-.\u{661}"] {
        assert_eq!(
            taken(&positional(&table, &[value]), "runbook"),
            Some(OsString::from(value)),
            "{value:?}"
        );
    }
}

#[test]
#[should_panic(expected = "opens with no dash")]
fn a_positional_name_that_opens_with_a_dash_is_refused() {
    table(&[
        HELP,
        Opt {
            names: &["-runbook"],
            kind: Kind::Positional,
        },
    ]);
}

#[test]
#[should_panic(expected = "opens with no dash")]
fn an_empty_positional_name_is_refused() {
    table(&[
        HELP,
        Opt {
            names: &[""],
            kind: Kind::Positional,
        },
    ]);
}

#[test]
#[should_panic(expected = "a positional row lists one name")]
fn a_positional_row_of_two_names_is_refused() {
    table(&[
        HELP,
        Opt {
            names: &["runbook", "path"],
            kind: Kind::Positional,
        },
    ]);
}

#[test]
fn the_destination_names_the_missing_or_unknown_word() {
    use crate::args::{Commands, Word};
    let words = [Word {
        word: "run",
        reader: Reader::new("t run", "usage: t run", "help", Prefixes::Select, &[HELP]),
    }];
    let parser = Commands::with_destination("t", "usage: t", "help", &words, "action");
    for (argv, why) in [
        (vec![], "the following arguments are required: action"),
        (
            vec!["bad".into()],
            "argument action: invalid choice: 'bad' (choose from 'run')",
        ),
    ] {
        assert_eq!(
            parser.parse(&argv),
            Parsed::Refused {
                code: 2,
                text: format!("usage: t\nt: error: {why}\n")
            }
        );
    }
}

/// Python 3.9's `argparse` with `-h`, `--dry-run` and the positionals `runbook` and `path` supplies
/// each row's values or the text behind `error: `; the usage line is this reader's own.
#[test]
fn two_positional_rows_take_the_values_argparse_gives_them_in_the_tables_order() {
    const PATH: Opt = Opt {
        names: &["path"],
        kind: Kind::Positional,
    };
    const DRY: Opt = Opt {
        names: &["--dry-run"],
        kind: Kind::Flag,
    };
    let table = [HELP, POSITIONAL, PATH, DRY];
    for (args, path) in [
        (&["a", "b"][..], "b"),
        (&["a", "--dry-run", "--", "b"], "b"),
        (&["--", "a", "b"], "b"),
        (&["a", "--", "b"], "b"),
        (&["a", "b", "--"], "b"),
        (&["a", "--", "--x"], "--x"),
    ] {
        let parsed = positional(&table, args);
        let values = (taken(&parsed, "runbook"), taken(&parsed, "path"));
        let expected = (Some(OsString::from("a")), Some(OsString::from(path)));
        assert_eq!(values, expected, "{args:?}");
    }
    for (args, message) in [
        (
            &[][..],
            "the following arguments are required: runbook, path",
        ),
        (&["a"], "the following arguments are required: path"),
        (&["-x", "a"], "the following arguments are required: path"),
        (&["a", "--x", "b"], "unrecognized arguments: --x"),
        (&["--x", "a", "b"], "unrecognized arguments: --x"),
        (&["a", "b", "c"], "unrecognized arguments: c"),
        (&["a", "--", "b", "c"], "unrecognized arguments: c"),
        (&["--", "a", "--", "b"], "unrecognized arguments: b"),
        (&["a", "--", "b", "--"], "unrecognized arguments: --"),
        (
            &["a", "--dry-run", "b", "--", "c"],
            "unrecognized arguments: c",
        ),
        (&["a", "--", "--", "b"], "unrecognized arguments: b"),
        (&["a", "--", "--", "--"], "unrecognized arguments: --"),
        (&["--", "--"], "the following arguments are required: path"),
    ] {
        assert_eq!(positional(&table, args), refused(message), "{args:?}");
    }
    // Python 3.9.25 gives the row `path` the empty list `[]` on each of these lines.
    for (args, runbook) in [
        (&["a", "--", "--"][..], "a"),
        (&["--", "a", "--"], "a"),
        (&["--", "--", "--"], "--"),
        (&["--", "-h", "--"], "-h"),
        (&["--dry-run", "a", "--", "--"], "a"),
    ] {
        let Parsed::Run(values) = positional(&table, args) else {
            panic!("{args:?} is read");
        };
        assert_eq!(values.get("runbook"), Some(OsStr::new(runbook)), "{args:?}");
        assert!(values.all("path").is_empty(), "{args:?}");
        assert_eq!(values.get("path"), None, "{args:?}");
    }
    // The first `--` ends option parsing; `path` takes the final `--` as its value.
    let parsed = positional(&table, &["a", "--dry-run", "--", "--"]);
    let values = (taken(&parsed, "runbook"), taken(&parsed, "path"));
    let expected = (Some(OsString::from("a")), Some(OsString::from("--")));
    assert_eq!(values, expected);
    // Python 3.9.25 with a required `--inputs` beside the two rows: `path` holds the empty list, so
    // the refusal names `--inputs` alone and stands ahead of the leftover `b`.
    let required = [HELP, POSITIONAL, PATH, INPUTS];
    assert_eq!(
        positional(&required, &["a", "--", "--", "b"]),
        refused("the following arguments are required: --inputs")
    );
}

fn codes(codes: &[u32]) -> Text {
    Text::from_code_points(codes.iter().copied()).expect("code points")
}

fn decoded(args: &[Text]) -> Parsed<Values<Text>, Text> {
    let reader = Reader::new(
        "tool",
        "usage: tool [options]",
        "help\n",
        Prefixes::Refuse,
        &OPTIONS,
    );
    reader.parse_decoded(args)
}

/// Under GB2312 the bytes `6D C3 A0` decode to `m` and two escapes and the bytes `6D A8 A4` to
/// `m` and U+00E0; both texts encode back to the UTF-8 bytes `6D C3 A0`.
#[test]
fn two_decoded_arguments_of_one_utf_8_form_stay_two_values() {
    let escapes = codes(&[0x6d, 0xdcc3, 0xdca0]);
    let letter = codes(&[0x6d, 0xe0]);
    assert_ne!(escapes, letter);
    assert_eq!(escapes.to_os(), letter.to_os());
    let attached = |name: &str, value: &Text| text!(name, "=", value);
    for args in [
        vec![
            Text::from("--base"),
            escapes.clone(),
            Text::from("--head"),
            letter.clone(),
        ],
        vec![attached("--base", &escapes), attached("--head", &letter)],
        vec![
            attached("--head", &letter),
            Text::from("--base"),
            escapes.clone(),
        ],
    ] {
        let Parsed::Run(values) = decoded(&args) else {
            panic!("{args:?} is read");
        };
        assert_eq!(values.get("--base"), Some(&escapes), "{args:?}");
        assert_eq!(values.get("--head"), Some(&letter), "{args:?}");
        assert_eq!(values.all("--shard"), &[] as &[Text], "{args:?}");
    }
}

#[test]
fn a_decoded_refusal_holds_each_argument_as_its_code_points() {
    let lead = "usage: tool [options]\ntool: error: ";
    let letter = codes(&[0x2d, 0x2d, 0x62, 0xe9]);
    let escape = codes(&[0x2d, 0x2d, 0x62, 0xdce9]);
    let spelled = Text::from("--b\\udce9");
    let refusal = decoded(&[letter.clone(), escape.clone(), spelled.clone()]);
    let wanted = text!(
        lead,
        "unrecognized arguments: ",
        letter,
        " ",
        escape,
        " ",
        spelled,
        "\n"
    );
    assert_eq!(
        refusal,
        Parsed::Refused {
            code: 2,
            text: wanted.clone()
        }
    );
    // As a `String` the escape and its six-character spelling read alike; the text keeps them
    // apart.
    assert_eq!(
        wanted.to_string(),
        format!("{lead}unrecognized arguments: --b\u{e9} --b\\udce9 --b\\udce9\n")
    );
    let digits = codes(&[0x30, 0xdce9]);
    let judged = decoded(&[Text::from("--max-mutants"), digits]);
    let wanted = text!(lead, "argument --max-mutants: a positive integer\n");
    assert_eq!(
        judged,
        Parsed::Refused {
            code: 2,
            text: wanted
        }
    );
    let flag = [HELP, DRY_RUN];
    let reader = Reader::new("tool", "usage", "help\n", Prefixes::Select, &flag);
    let explicit = codes(&[0xe9, 0xdce9]);
    let refusal = reader.parse_decoded(&[text!("--dry-run=", explicit)]);
    let wanted = Text::from(
        "usage\ntool: error: argument --dry-run: ignored explicit argument '\u{e9}\\udce9'\n",
    );
    assert_eq!(
        refusal,
        Parsed::Refused {
            code: 2,
            text: wanted
        }
    );
    let ambiguous = [HELP, value(&["--base"], any), value(&["--bare"], any)];
    let reader = Reader::new("tool", "usage", "help\n", Prefixes::Select, &ambiguous);
    let prefix = text!("--ba=", escape);
    let wanted = text!("ambiguous option: ", prefix, " could match --base, --bare");
    assert_eq!(reader.reads_decoded(&prefix), Err(wanted));
    assert_eq!(reader.reads_decoded(&Text::from("--")), Ok(Reads::End));
    assert_eq!(reader.reads_decoded(&letter), Ok(Reads::Unknown));
    assert_eq!(reader.reads_decoded(&codes(&[0xe9])), Ok(Reads::Value));
    assert_eq!(
        reader.reads_decoded(&Text::from("--bas")),
        Ok(Reads::Option)
    );
}

const DRY_RUN: Opt = Opt {
    names: &["--dry-run"],
    kind: Kind::Flag,
};

/// `Text::from_os` gives the decoded form of a word that is UTF-8 with escapes, so the two
/// readings of such words agree: each value's text encodes back to the word's value, and the
/// refusal's text displays as the word reader's `String`.
#[test]
fn a_decoded_reading_of_utf_8_words_gives_what_the_word_reading_gives() {
    let table = [
        HELP,
        POSITIONAL,
        DRY_RUN,
        value(&["--base"], given),
        value(&["--bare"], any),
        value(&["--max-mutants"], positive),
        Opt {
            names: &["--kind"],
            kind: Kind::Choice {
                required: false,
                choices: &["one", "two"],
            },
        },
        Opt {
            names: &["--each"],
            kind: Kind::Many {
                required: false,
                check: given,
            },
        },
    ];
    let reader = Reader::new("tool", "usage: tool", "help\n", Prefixes::Select, &table);
    let rows: [&[&[u8]]; 22] = [
        &[b"a"],
        &[],
        &[b"-h"],
        &[b"--help=x"],
        &[b"-hx\xe9"],
        &[b"a", b"--base", b"r\xc3\xa9"],
        &[b"a", b"--base=r\xe9", b"--bare", b"\xc3"],
        &[b"a", b"--ba", b"x"],
        &[b"a", b"--ba=\xe9"],
        &[b"a", b"--bas", b""],
        &[b"a", b"--max-mutants", b"0\xe9"],
        &[b"a", b"--max-mutants=7"],
        &[b"a", b"--kind", b"tw\xc3\xb3"],
        &[b"a", b"--kind=two"],
        &[b"a", b"--each", b"x", b"\xff", b"--dry-run"],
        &[b"a", b"--each"],
        &[b"a", b"--dry-run=\xe9"],
        &[b"a", b"--b\xe9", b"--c\xc3\xa9", b"b"],
        &[b"--", b"-\xe9"],
        &[b"-\xe9"],
        &[b"a", b"-1", b"- \xe9"],
        &[b"--base"],
    ];
    for row in rows {
        let words: Vec<OsString> = row
            .iter()
            .map(|word| OsStr::from_bytes(word).to_owned())
            .collect();
        let texts: Vec<Text> = words.iter().map(|word| Text::from_os(word)).collect();
        let back = |text: &Text| text.to_os().expect("a decoded word encodes");
        let (known, known_decoded) = (
            reader.parse_known(&words),
            reader.parse_known_decoded(&texts),
        );
        let decoded = match known_decoded {
            Parsed::Run((values, extras)) => {
                for option in &table {
                    let name = option.names[0];
                    let Parsed::Run((words, _)) = &known else {
                        panic!("{row:?}: the word reading runs");
                    };
                    let texts: Vec<OsString> = values.all(name).iter().map(back).collect();
                    assert_eq!(words.all(name), texts, "{row:?} {name}");
                    assert_eq!(words.flag(name), values.flag(name), "{row:?} {name}");
                }
                Parsed::Run(extras.iter().map(back).collect::<Vec<_>>())
            }
            Parsed::Help(text) => Parsed::Help(text),
            Parsed::Refused { code, text } => Parsed::Refused {
                code,
                text: text.to_string(),
            },
        };
        assert_eq!(known.map(|(_, extras)| extras), decoded, "{row:?}");
        let whole = match reader.parse_decoded(&texts) {
            Parsed::Run(_) => Parsed::Run(()),
            Parsed::Help(text) => Parsed::Help(text),
            Parsed::Refused { code, text } => Parsed::Refused {
                code,
                text: text.to_string(),
            },
        };
        assert_eq!(reader.parse(&words).map(drop), whole, "{row:?}");
        for (word, text) in words.iter().zip(&texts) {
            let read = reader.reads_decoded(text).map_err(|text| text.to_string());
            assert_eq!(reader.reads(word), read, "{row:?}");
        }
    }
}
