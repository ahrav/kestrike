//! The one header is valid as C and as C++, programs of both languages link
//! the library that ships through it, and the crate's root holds the
//! header's calls alone.
//!
//! The header case compiles `include/kestrike.h` alone, as C11 with the
//! host's `cc` and as C++17 with its `c++`, pedantic and with warnings as
//! errors. The probe case compiles `header/probe.c` both ways against the
//! library [`shipped::library`] builds and holds each line the two programs
//! print to the number the header states beside it, and does the same with
//! `header/first.c`, a caller's first program, whose one line is the answer
//! of a start from a whole record. The source case reads
//! this crate's root: it opens with its import of the boundary and its
//! refusal of a build whose panics do not unwind, every exported item is one call
//! of the boundary's
//! guard around the boundary function of its own name with its own
//! parameters, and the exported names are the ones the header declares. The
//! ladder case holds the four numbers of the fetch ladder that the header
//! states to the engine's own constants. The
//! control case plants a defect for each check and shows that it then
//! fails.
//!
//! The cases need `cc` and `c++` beside the native install, and have no
//! skip: a host without one of them fails the case that starts it, with
//! that compiler's name in the failure.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

mod shipped;

use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike::net::FetchConfig;

/// The two languages the header is valid as: the host's compiler for each,
/// and the words that select the language and its standard.
const LANGUAGES: [(&str, [&str; 3]); 2] = [
    ("cc", ["-x", "c", "-std=c11"]),
    ("c++", ["-x", "c++", "-std=c++17"]),
];

/// The words under which a warning, a pedantic one among them, is an error.
const STRICT: [&str; 4] = ["-pedantic", "-Wall", "-Wextra", "-Werror"];

/// The names of the probe's lines, in the order it prints them.
const LINES: [&str; 29] = [
    "version",
    "initializer-size",
    "initializer-version",
    "initializer-rest",
    "start-null",
    "start-resized",
    "start-reversioned",
    "start-no-credential",
    "start-no-nodes",
    "result-slot",
    "result-generation",
    "stop-nothing",
    "handle-nothing",
    "now-nothing",
    "counters-nothing",
    "get-nothing",
    "invalidate-nothing",
    "lend-nothing",
    "lent-write-nothing",
    "lent-put-nothing",
    "lent-release-nothing",
    "take-nothing",
    "wait-nothing",
    "cancel-nothing",
    "completion-release-nothing",
    "submit-entry",
    "lending-slot",
    "written",
    "ended",
];

/// The name of the one line the first program prints where its start is
/// refused.
const FIRST: [&str; 1] = ["start"];

/// The directory of the header, which a program names to its compiler.
fn include() -> PathBuf {
    shipped::crate_dir().join("include")
}

/// Compiles `source` alone with `compiler` under `language`'s words and
/// [`STRICT`], with no output file, and returns the compiler's own words
/// where it refused the source.
///
/// # Panics
///
/// Panics, naming the compiler, where it does not start, and where it ended
/// with no exit status of its own: a compiler that a signal ended refused
/// no source.
fn compiled(compiler: &str, language: &[&str], source: &Path) -> Result<(), String> {
    let run = Command::new(compiler)
        .args(language)
        .args(STRICT)
        .arg("-fsyntax-only")
        .arg(source)
        .output()
        .unwrap_or_else(|error| panic!("{compiler} did not start: {error}"));
    let code = run.status.code();
    assert!(
        code.is_some(),
        "{compiler} ended with no exit status: {}",
        run.status
    );
    match run.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&run.stderr).into_owned()),
    }
}

/// What `header/<name>.c` prints, compiled with `compiler` under
/// `language`'s words and [`STRICT`] and linked against `library`.
fn probe(library: &Path, compiler: &str, language: &[&str], name: &str) -> String {
    let mut compile = Command::new(compiler);
    compile.args(language).args(STRICT).arg("-I").arg(include());
    compile.arg(shipped::crate_dir().join(format!("tests/header/{name}.c")));
    shipped::program(library, "header", name, &mut compile, &["-lkestrike_c"])
}

/// Checks what a program printed: each line is a name of `lines`, in that
/// order, and two equal numbers, what the library gave and what the header
/// states. Names the first line that is not.
fn agreed(printed: &str, lines: &[&str]) -> Result<(), String> {
    let mut names = lines.iter();
    for line in printed.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let numbers = |got: &str, want: &str| got.parse::<u64>().is_ok() && got == want;
        match (names.next(), &fields[..]) {
            (Some(name), [named, got, want]) if name == named && numbers(got, want) => {}
            _ => return Err(format!("the probe printed `{line}`")),
        }
    }
    match names.next() {
        None => Ok(()),
        Some(name) => Err(format!("the probe printed no line `{name}`")),
    }
}

/// The fetch ladder's four numbers as the header names them, each beside the
/// engine's own constant, which stays its one owner.
const LADDER: [(&str, u64); 4] = [
    ("KESTRIKE_FETCH_RETRY_US_MIN", FetchConfig::MIN_RETRY_US),
    (
        "KESTRIKE_FETCH_RETRY_US_DEFAULT",
        FetchConfig::DEFAULT_RETRY_US,
    ),
    (
        "KESTRIKE_FETCH_ATTEMPTS_MIN",
        FetchConfig::MIN_ATTEMPTS as u64,
    ),
    (
        "KESTRIKE_FETCH_ATTEMPTS_DEFAULT",
        FetchConfig::DEFAULT_ATTEMPTS as u64,
    ),
];

/// The number `header` states for the constant `name`: what stands behind
/// `#define <name> ` on the constant's own line. None where the header holds
/// no such line or the line states no number.
fn stated(header: &str, name: &str) -> Option<u64> {
    let opening = format!("#define {name} ");
    let line = header.lines().find(|line| line.starts_with(&opening))?;
    line[opening.len()..].trim().parse().ok()
}

/// The calls `header` declares: each name that opens with `kestrike_` and
/// stands ahead of a parenthesis, with or without white space between the
/// two, outside the header's comments, sorted.
fn declared(header: &str) -> Vec<String> {
    let code: String = (header.split("/*"))
        .map(|piece| piece.split_once("*/").map_or(piece, |(_, code)| code))
        .collect();
    let name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    let mut calls: Vec<String> = (code.match_indices("kestrike_"))
        .filter(|(at, _)| !code[..*at].ends_with(name))
        .filter_map(|(at, _)| {
            let end = code[at..].find(|c| !name(c))?;
            code[at + end..]
                .trim_start()
                .starts_with('(')
                .then(|| code[at..at + end].to_owned())
        })
        .collect();
    calls.sort();
    calls
}

/// The names `root`, the text of the crate's root, exports, sorted, where
/// the root holds its import of the boundary, its one refusal of a build
/// whose panics do not unwind, and exported items alone, each
/// of the one closed form: an item with no parameter passes the boundary
/// function of its name to the boundary's guard, and every other item
/// passes the guard one call of the boundary function of its name with its
/// own parameters, in order, inside an `unsafe` block where the item is
/// `unsafe` and bare where it is not. Names the first item that is of
/// another form.
fn exported(root: &str) -> Result<Vec<String>, String> {
    let code = |line: &&str| !line.is_empty() && !line.starts_with("//");
    let lines: Vec<&str> = root.lines().map(str::trim).filter(code).collect();
    let text = lines.join(" ");
    let mut items = text.split("#[unsafe(no_mangle)] ");
    let import = "use kestrike::native::hosted::boundary; ";
    let refusal = "#[cfg(not(panic = \"unwind\"))] compile_error!(\"";
    let opening = items.next().unwrap_or_default();
    let words = (opening.strip_prefix(import))
        .and_then(|rest| rest.strip_prefix(refusal))
        .and_then(|rest| rest.strip_suffix("\"); "));
    if !words.is_some_and(|words| !words.contains('"')) {
        let opens = "the root opens with more or less than its import of the boundary and its refusal of a build whose panics do not unwind";
        return Err(opens.to_owned());
    }
    let mut names = Vec::new();
    for item in items {
        let other = || format!("an exported item of another form: `{item}`");
        let (signature, body) = item.trim_end().split_once(" { ").ok_or_else(other)?;
        let (opening, rest) = signature.split_once(" fn kestrike_").ok_or_else(other)?;
        let (name, rest) = rest.split_once('(').ok_or_else(other)?;
        let (parameters, _) = rest.split_once(") -> ").ok_or_else(other)?;
        let named = |parameter: &str| Some(parameter.split_once(':')?.0.trim().to_owned());
        let stated = |parameter: &&str| !parameter.trim().is_empty();
        let passed: Vec<String> = (parameters.split(',').filter(stated))
            .map(named)
            .collect::<Option<_>>()
            .ok_or_else(other)?;
        let called = format!("boundary::{name}({})", passed.join(", "));
        let form = match (passed.is_empty(), opening) {
            (true, "pub extern \"C\"") => format!("boundary::guarded(boundary::{name}) }}"),
            (false, "pub extern \"C\"") => format!("boundary::guarded(|| {called}) }}"),
            (false, "pub unsafe extern \"C\"") => {
                format!("boundary::guarded(|| unsafe {{ {called} }}) }}")
            }
            _ => return Err(other()),
        };
        if body != form {
            return Err(other());
        }
        names.push(format!("kestrike_{name}"));
    }
    names.sort();
    Ok(names)
}

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod interface {
    use std::fs;

    use super::{
        FIRST, LADDER, LANGUAGES, LINES, agreed, compiled, declared, exported, include, probe,
        shipped, stated,
    };

    /// The crate's root, as the checkout under test holds it: read where the
    /// header is read, so the rule judges the root of the library the other
    /// cases build.
    fn root() -> String {
        fs::read_to_string(shipped::crate_dir().join("src/lib.rs")).expect("the crate's root")
    }

    /// The header alone is valid C11 and valid C++17, pedantic and with
    /// every warning an error.
    #[test]
    fn the_header_alone_compiles_as_c11_and_as_cpp17_with_warnings_as_errors() {
        let header = include().join("kestrike.h");
        for (compiler, language) in LANGUAGES {
            assert_eq!(compiled(compiler, &language, &header), Ok(()), "{compiler}");
        }
    }

    /// A C program and a C++ program include the header, link the shipped
    /// library and call it: the version call answers the header's version,
    /// the initializer writes the record's size and that version and zero
    /// into every other member, a start at another size or version returns
    /// the record's start error, a start with no record, a start whose only
    /// defect is its null credential and each call of a token that names
    /// nothing are refused, a record the hosted client refuses for its
    /// empty list of nodes returns that field's number, and no refused
    /// start wrote its result. A caller's
    /// first program, built the same two ways, starts from a whole record
    /// that names a mappings' file that does not stand, and its start
    /// answers the header's number of a refused `mappings`: every check of
    /// the record ahead of that read took the record.
    #[test]
    fn a_c_and_a_cpp_program_link_the_shipped_library_and_read_the_header_s_numbers_back() {
        let library = shipped::library();
        for (compiler, language) in LANGUAGES {
            let printed = probe(library, compiler, &language, "probe");
            assert_eq!(
                agreed(&printed, &LINES),
                Ok(()),
                "{compiler} printed {printed:?}"
            );
            let first = probe(library, compiler, &language, "first");
            assert_eq!(
                agreed(&first, &FIRST),
                Ok(()),
                "{compiler}: the first program printed {first:?}"
            );
        }
    }

    /// Every exported item of the crate's root is one guarded call of the
    /// boundary function of its name, and the exported names are the calls
    /// the header declares.
    #[test]
    fn the_root_holds_one_guarded_call_for_each_call_the_header_declares() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        let calls = declared(&header);
        assert!(!calls.is_empty(), "the header declares its calls");
        assert_eq!(exported(&root()), Ok(calls));
    }

    /// The fetch ladder's four numbers in the header are the engine's own
    /// constants: the least retry time and resend count a start takes, and
    /// the two a product ships. A header that states another number than
    /// the engine holds fails here, so the engine stays the numbers' owner.
    #[test]
    fn the_header_s_fetch_ladder_numbers_are_the_engine_s_own() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        for (name, engine) in LADDER {
            assert_eq!(stated(&header, name), Some(engine), "{name}");
        }
    }

    /// Each check fails on its planted defect. A header with a member named
    /// by a C++ keyword is refused as C++ and taken as C; one with a C++
    /// namespace is refused as C and taken as C++; one with an array of no
    /// element is refused as both, for the pedantic warning alone. A
    /// probe's output with one number off, a line short or a line of
    /// another name is not agreed. A root whose item calls the boundary
    /// unguarded, runs a second statement, calls a function of another name
    /// or drops a parameter is of another form; so is one whose item that
    /// is not `unsafe` calls unguarded, calls inside an `unsafe` block,
    /// calls a function of another name or passes its parameters in another
    /// order. A root with one export more than the header declares gives
    /// another list of names. A header
    /// that declares a call with white space ahead of its parameter list
    /// declares it all the same. A root with no refusal of a build whose
    /// panics do not unwind, or with a refusal of the aborting strategy
    /// alone, opens with less than the rule asks. A header whose constant
    /// of the fetch ladder is another number reads as that number, and one
    /// without the constant reads as none.
    #[test]
    fn control_each_check_fails_on_its_planted_defect() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        let own = shipped::own_dir("header");
        let plants = [
            ("struct planted { int new; };", [true, false]),
            ("namespace planted {}", [false, true]),
            ("typedef int planted[0];", [false, false]),
        ];
        for (plant, taken) in plants {
            let planted = own.join("planted.h");
            fs::write(&planted, format!("{header}\n{plant}\n")).expect("the planted header");
            for ((compiler, language), taken) in LANGUAGES.into_iter().zip(taken) {
                let compiled = compiled(compiler, &language, &planted);
                assert_eq!(
                    compiled.is_ok(),
                    taken,
                    "{compiler} on `{plant}`: {compiled:?}"
                );
            }
        }
        fs::remove_dir_all(&own).expect("the planted header's directory is removed");

        let printed: String = LINES.iter().map(|name| format!("{name} 1 1\n")).collect();
        assert_eq!(agreed(&printed, &LINES), Ok(()));
        let off = printed.replacen("version 1 1", "version 2 1", 1);
        assert_eq!(
            agreed(&off, &LINES),
            Err("the probe printed `version 2 1`".to_owned())
        );
        let short = printed.replacen("ended 1 1\n", "", 1);
        let lacking = Err("the probe printed no line `ended`".to_owned());
        assert_eq!(agreed(&short, &LINES), lacking);
        let renamed = printed.replacen("now-nothing", "now", 1);
        assert_eq!(
            agreed(&renamed, &LINES),
            Err("the probe printed `now 1 1`".to_owned())
        );

        let guarded = "boundary::guarded(|| unsafe { boundary::stop(runtime, report) })";
        let root = root();
        let unsafe_item = (
            guarded,
            "fn kestrike_stop(",
            [
                "unsafe { boundary::stop(runtime, report) }",
                "boundary::guarded(|| unsafe { boundary::stop(runtime, report) });\n    0",
                "boundary::guarded(|| unsafe { boundary::start(runtime, report) })",
                "boundary::guarded(|| unsafe { boundary::stop(runtime) })",
            ],
        );
        let safe_item = (
            "boundary::guarded(|| boundary::lent_release(handle, loan))",
            "fn kestrike_lent_release(",
            [
                "boundary::lent_release(handle, loan)",
                "boundary::guarded(|| unsafe { boundary::lent_release(handle, loan) })",
                "boundary::guarded(|| boundary::completion_release(handle, loan))",
                "boundary::guarded(|| boundary::lent_release(loan, handle))",
            ],
        );
        for (guarded, item, defects) in [unsafe_item, safe_item] {
            assert!(root.contains(guarded), "the root holds the planted item");
            for defect in defects {
                let planted = exported(&root.replacen(guarded, defect, 1));
                let refused = planted.expect_err(defect);
                assert!(refused.contains(item), "{defect}: {refused}");
            }
        }
        let more = format!(
            "{root}\n#[unsafe(no_mangle)]\npub extern \"C\" fn kestrike_planted() -> u32 {{\n    boundary::guarded(boundary::planted)\n}}\n"
        );
        let exports = exported(&more).expect("the planted export is of the closed form");
        assert!(exports.contains(&"kestrike_planted".to_owned()));
        assert_ne!(exports, declared(&header));
        let refusal = "#[cfg(not(panic = \"unwind\"))]";
        let lacking: String = (root.lines())
            .filter(|line| !line.starts_with(refusal) && !line.starts_with("compile_error!"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_ne!(lacking, root, "the root's refusal is the planted item");
        let weaker = root.replacen(refusal, "#[cfg(panic = \"abort\")]", 1);
        for (defect, planted) in [
            ("no refusal of a build whose panics do not unwind", lacking),
            ("a refusal of the aborting strategy alone", weaker),
        ] {
            let opening = exported(&planted).expect_err(defect);
            assert!(
                opening.starts_with("the root opens with"),
                "{defect}: {opening}"
            );
        }
        for spaced in ["kestrike_planted (void);", "kestrike_planted\n\t(void);"] {
            let calls = declared(&format!("{header}\nint32_t {spaced}\n"));
            let named = calls.contains(&"kestrike_planted".to_owned());
            assert!(
                named,
                "a call declared as `{spaced}` is a call of the header"
            );
        }

        let (name, engine) = LADDER[1];
        let own = format!("#define {name} {engine}");
        assert!(header.contains(&own), "the header states `{own}`");
        let other = header.replacen(&own, &format!("#define {name} {}", engine + 1), 1);
        assert_eq!(stated(&other, name), Some(engine + 1));
        assert_eq!(stated(&header.replacen(&own, "", 1), name), None);
    }
}
