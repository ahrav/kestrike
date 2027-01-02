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
//! of a start from a whole record, and with a copy of that program whose
//! one defect is a budget of zero, whose answer shows that the record
//! passed every check a start makes ahead of its last. The slot case runs
//! the first program from a copy whose record names two endpoints in its
//! one slot, an owner and its standby.
//! The scripted case links that program
//! against `header/scripted.c`, a stand-in for the library whose calls
//! answer what the case scripts, and holds what the program does behind
//! each answer of the start, of the get and of the stop to the header's
//! table "When the process may end": it keeps itself alive, or it ends
//! with a status that says whether each call answered. The source case reads
//! this crate's root: it opens with its import of the boundary and its
//! refusal of a build whose panics do not unwind, every exported item is one call
//! of the boundary's
//! guard around the boundary function of its own name with its own
//! parameters, and the exported names are the ones the header declares, each
//! with the header's names for its parameters in the header's order. The
//! definitions' case plants a second definition of an export under a build
//! setting, its attribute ahead of the item's export mark and behind it,
//! and holds the root's form to refuse each. The
//! ladder case holds the four numbers of the fetch ladder to the engine's
//! own constants, as each of the two compilers reads them from the header. The
//! members case reads the comment ahead of a put's record for each member's
//! name. The statuses case checks each header wire status number against
//! its engine `Status` name. The
//! control case plants a defect for each check and shows that it then
//! fails.
//!
//! The cases need `cc` and `c++` beside the native install, and have no
//! skip: a host without one of them fails the case that starts it, with
//! that compiler's name in the failure. The probe case also needs a CPU
//! below the native environment's limit on a core's number for the start's
//! polling thread: on a host that allows that thread none, the first
//! program's start answers the thread's stage ahead of the mappings' read,
//! and the case fails and says so.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

mod languages;
mod shipped;

use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike::net::FetchConfig;
use languages::{LANGUAGES, STRICT, compiled, include, uncommented};

/// The names of the probe's lines, in the order it prints them.
const LINES: [&str; 34] = [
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
    "peers-nothing",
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
    "rekey-nothing",
    "submit-entry",
    "lending-slot",
    "written",
    "count",
    "ended",
    "start-few-fetch-boxes",
    "start-many-fetch-boxes",
];

/// The name of the one line the first program prints where its start is
/// refused.
const FIRST: [&str; 1] = ["start"];

/// The status the stand-in ends a process with from its `pause`: the first
/// program reached its hold.
const HELD: i32 = 77;

/// The status the stand-in's start ends a process with where the action of
/// `SIGPIPE`, of `SIGXFSZ`, of `SIGTERM` or of `SIGINT` is not ignore.
const UNGUARDED: i32 = 78;

/// The words of a shell that sets the action of `SIGPIPE`, of `SIGXFSZ`,
/// of `SIGTERM` and of `SIGINT` to ignore and then replaces itself with
/// the program named behind them, which so begins with the four actions at
/// ignore.
const IGNORING: &str = "trap '' PIPE XFSZ TERM INT; exec \"$0\"";

/// One script of the stand-in: the words its calls read from the
/// environment, and what the first program then does, its exit status and
/// the name that opens each line it prints.
type Script = (
    &'static [(&'static str, &'static str)],
    i32,
    &'static [&'static str],
);

/// What the first program does behind each answer of the start, of the get
/// and of the stop, read off the header's table "When the process may end".
/// The process stays alive when start or stop returns `KESTRIKE_PANICKED`,
/// the library's number for a caught panic, when the start returns
/// `KESTRIKE_START_CONTAINED`, and when the stop's report names the start's
/// stages, which a stop writes that returned on a containment's notice.
/// The process also stays alive when `kestrike_stop` returns
/// `KESTRIKE_REFUSED`, since a refused stop leaves the runtime as it stood.
/// The program enters each hold silently.
/// The program exits on every other return code:
/// with 0 where each call answered, a start refused ahead of any native
/// step or at a stage among them, each of which the table reads "may end",
/// and a stop that left a stage held, beside the contained outcome or the
/// stopped one; and
/// with 1 behind a get the hosted client refused, whose cause it prints.
/// The refused stages are the first and the last number of each row of
/// stages in the table, and three between. The two scripts of a
/// containment stand last, behind the rows the controls name by their
/// place.
const SCRIPTS: [Script; 18] = [
    (&[("KESTRIKE_SCRIPT_START", "panicked")], HELD, &[]),
    (&[("KESTRIKE_SCRIPT_START", "refused")], 0, &["start"]),
    (&[], 0, &["start", "get-outcome", "stop-outcome-present"]),
    (
        &[("KESTRIKE_SCRIPT_GET", "refused")],
        1,
        &["start", "get-cause", "stop-outcome-present"],
    ),
    (
        &[("KESTRIKE_SCRIPT_STOP", "panicked")],
        HELD,
        &["start", "get-outcome"],
    ),
    (
        &[("KESTRIKE_SCRIPT_STOP", "refused")],
        HELD,
        &["start", "get-outcome"],
    ),
    (
        &[("KESTRIKE_SCRIPT_STOP", "held")],
        0,
        &["start", "get-outcome", "stop-outcome-present"],
    ),
    (
        &[("KESTRIKE_SCRIPT_STOP", "held-stopped")],
        0,
        &["start", "get-outcome", "stop-outcome-present"],
    ),
    (&[("KESTRIKE_SCRIPT_START", "thread")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "arena")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "environment")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "registration")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "caller-attach")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "port-attach")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "map")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "driver")], 0, &["start"]),
    (&[("KESTRIKE_SCRIPT_START", "contained")], HELD, &[]),
    (
        &[("KESTRIKE_SCRIPT_STOP", "noticed")],
        HELD,
        &["start", "get-outcome"],
    ),
];

/// What the program at `source` prints, compiled with `compiler` under
/// `language`'s words and [`STRICT`] and linked against `library`.
fn probe(library: &Path, compiler: &str, language: &[&str], source: &Path) -> String {
    let mut compile = Command::new(compiler);
    compile.args(language).args(STRICT).arg("-I").arg(include());
    let name = source.file_stem().and_then(|name| name.to_str());
    let name = name.expect("the program's source has a name");
    shipped::program(
        library,
        "header",
        name,
        compile.arg(source),
        &["-lkestrike_c"],
    )
}

/// The source of `header/<name>.c` in the checkout under test.
fn program(name: &str) -> PathBuf {
    shipped::crate_dir().join(format!("tests/header/{name}.c"))
}

/// `first`, the text of the first program, with its engine's budget at zero
/// and the budget's start error as the number it prints beside its start's
/// answer. The budget's check, which holds the whole of the start's charges
/// against it, is the last check a start makes ahead of a native step,
/// behind the path's form and every other check of the record, so the
/// copy's start answers the budget's number only where the record passed
/// each of those.
fn unbudgeted(first: &str) -> String {
    let budget = "config.engine_bytes = 64 * 1024 * 1024;";
    let expected = "answer, KESTRIKE_START_CONFIG_MAPPINGS);";
    let stands = first.contains(budget) && first.contains(expected);
    assert!(stands, "the first program states its budget and its number");
    let unbudgeted = first.replacen(budget, "config.engine_bytes = 0;", 1);
    let named = "answer, KESTRIKE_START_CONFIG_DATAPLANE_ENGINE_BYTES);";
    unbudgeted.replacen(expected, named, 1)
}

/// `first`, the text of the first program, as a caller writes a slot of an
/// owner and its standby: a second peer at the next address, a second
/// client as the first, both endpoints in the record's one slot, a second
/// buffer for a put's fragments, so that each client has one to send from.
/// Each change replaces one statement of the program, which the copy must
/// hold, so the copy differs from the first program by its two endpoints
/// alone.
fn paired(first: &str) -> String {
    let changes = [
        (
            "{ KESTRIKE_POOL_READ_RESPONSE, 1, 16384 },",
            "{ KESTRIKE_POOL_READ_RESPONSE, 2, 16384 },",
        ),
        (
            "static const kestrike_peer peers[1] = { { { 10, 0, 2, 7 }, 9000 } };",
            "static const kestrike_peer peers[2] = {\n\t{ { 10, 0, 2, 7 }, 9000 },\n\t{ { 10, 0, 2, 8 }, 9000 },\n};",
        ),
        (
            "static const uint32_t endpoints[1] = { 0 };",
            "static const uint32_t endpoints[2] = { 0, 1 };",
        ),
        (
            "static const kestrike_slot slots[1] = { { endpoints, 1, 1 } };",
            "static const kestrike_slot slots[1] = { { endpoints, 2, 1 } };",
        ),
        (
            "\tkestrike_client client;\n",
            "\tkestrike_client client;\n\tkestrike_client both[2];\n",
        ),
        ("config.peers_count = 1;", "config.peers_count = 2;"),
        (
            "config.clients = &client;",
            "both[0] = client;\n\tboth[1] = client;\n\tconfig.clients = both;",
        ),
        ("config.clients_count = 1;", "config.clients_count = 2;"),
    ];
    let mut paired = first.to_owned();
    for (stated, written) in changes {
        let stands = paired.contains(stated);
        assert!(stands, "the first program states `{stated}`");
        paired = paired.replacen(stated, written, 1);
    }
    paired
}

/// What `text`, a copy of the first program's source, prints: [`probe`] of
/// the copy, written into a directory of this call's own.
fn copied(library: &Path, compiler: &str, language: &[&str], text: &str) -> String {
    let own = shipped::own_dir("header");
    let source = own.join("first.c");
    std::fs::write(&source, text).expect("the copy's source is written");
    let printed = probe(library, compiler, language, &source);
    std::fs::remove_dir_all(&own).expect("the copy's directory is removed");
    printed
}

/// What `first`, the text of the first program, does against the stand-in
/// for the library under each script of [`SCRIPTS`], in their order: its
/// exit status and the name that opens each line it printed. The stand-in,
/// `header/scripted.c`, is built as C under [`STRICT`] with the library's
/// file name in a directory of this call's own, and the program is built
/// the same way from a copy of `first` there and linked against it. Each
/// run starts as a shell under [`IGNORING`], from an environment of its
/// script's words alone, so the program begins with the four actions at
/// ignore. The stand-in sets the four to the default at its load, so its
/// start reads what the program set, and no run's status rests on the
/// actions this process was started with.
fn scripted(first: &str) -> Vec<(Option<i32>, Vec<String>)> {
    let own = shipped::own_dir("header");
    let (compiler, language) = LANGUAGES[0];
    let mut library = Command::new(compiler);
    library.args(language).args(STRICT).arg("-I").arg(include());
    library.args(["-shared", "-fPIC"]);
    library.arg(shipped::crate_dir().join("tests/header/scripted.c"));
    shipped::output(library.arg("-o").arg(own.join("libkestrike_c.so")));
    let source = own.join("first.c");
    std::fs::write(&source, first).expect("the program's source is written");
    let binary = own.join("first");
    let mut program = Command::new(compiler);
    program.args(language).args(STRICT).arg("-I").arg(include());
    program
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .arg("-L")
        .arg(&own);
    program.args(["-Xlinker", "-rpath", "-Xlinker"]).arg(&own);
    shipped::output(program.arg("-lkestrike_c"));
    let run = |(script, ..): &Script| {
        let mut run = Command::new("/bin/sh");
        run.args(["-c", IGNORING]).arg(&binary);
        let run = run.env_clear().envs(script.iter().copied()).output();
        let run = run.expect("the first program starts");
        let printed = String::from_utf8(run.stdout).expect("the first program prints UTF-8");
        let name = |line: &str| line.split(' ').next().unwrap_or_default().to_owned();
        (run.status.code(), printed.lines().map(name).collect())
    };
    let runs = SCRIPTS.iter().map(run).collect();
    std::fs::remove_dir_all(&own).expect("the program's directory is removed");
    runs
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

/// `header` with one check behind it for each number of [`LADDER`]: a
/// condition of the preprocessor that stops the compile with the constant's
/// name unless the compiler reads the constant as the engine's own number.
/// A constant that no line a compiler reads defines stops it as well. So
/// what a compile of the text holds is the value a caller's compiler takes
/// from the header, and not the spelling of a line.
fn laddered(header: &str) -> String {
    let check = |(name, engine): &(&str, u64)| {
        format!(
            "#if !defined({name}) || {name} != {engine}\n#error {name} is not {engine}, the number the engine holds\n#endif\n"
        )
    };
    let checks: String = LADDER.iter().map(check).collect();
    format!("{header}\n{checks}")
}

/// What each of the two compilers says of `header` under the ladder's
/// checks, [`laddered`], written into a directory of this call's own: the
/// compiler's words where it refused the text.
fn ladder(header: &str) -> [Result<(), String>; 2] {
    let own = shipped::own_dir("header");
    let checked = own.join("laddered.h");
    std::fs::write(&checked, laddered(header)).expect("the checked header is written");
    let read = LANGUAGES.map(|(compiler, language)| compiled(compiler, &language, &checked));
    std::fs::remove_dir_all(&own).expect("the checked header's directory is removed");
    read
}

/// One call: its name and its parameters' names, in order.
type Call = (String, Vec<String>);

/// The calls `header` declares: each name that opens with `kestrike_` and
/// stands ahead of a parenthesis, with or without white space between the
/// two, outside the header's comments, with the names of its parameters in
/// the order the prototype states them, sorted by the call's name. A
/// parameter's name is the last name of its declaration, and a list of
/// `void` alone holds none. The rule reads names and their order: a
/// parameter's type and width are the ABI table's to hold.
fn declared(header: &str) -> Vec<Call> {
    let code = uncommented(header).expect("the header takes block comments alone");
    let name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    let named = |parameter: &str| {
        let parameter = parameter.trim();
        let at = parameter.rfind(|c| !name(c)).map_or(0, |at| at + 1);
        (parameter != "void").then(|| parameter[at..].to_owned())
    };
    let mut calls: Vec<Call> = (code.match_indices("kestrike_"))
        .filter(|(at, _)| !code[..*at].ends_with(name))
        .filter_map(|(at, _)| {
            let end = code[at..].find(|c| !name(c))?;
            let list = code[at + end..].trim_start().strip_prefix('(')?;
            let (list, _) = list.split_once(')')?;
            let parameters = list.split(',').filter_map(named).collect();
            Some((code[at..at + end].to_owned(), parameters))
        })
        .collect();
    calls.sort();
    calls
}

/// The items `root`, the text of the crate's root, exports, each with its
/// parameters' names in order, sorted by name, where
/// the root holds its import of the boundary, its one refusal of a build
/// whose panics do not unwind, and exported items alone, each
/// of the one closed form: an item with no parameter passes the boundary
/// function of its name to the boundary's guard, and every other item
/// passes the guard one call of the boundary function of its name with its
/// own parameters, in order, inside an `unsafe` block where the item is
/// `unsafe` and bare where it is not. Names the first item that is of
/// another form.
fn exported(root: &str) -> Result<Vec<Call>, String> {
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
        names.push((format!("kestrike_{name}"), passed));
    }
    names.sort();
    Ok(names)
}

/// `unnamed` returns the names of undocumented members of `record`.
fn unnamed(header: &str, record: &str) -> Result<Vec<String>, String> {
    let other = || format!("no struct `{record}` behind a comment of its own");
    let opening = format!("typedef struct {record} {{");
    let (ahead, behind) = header.split_once(&opening).ok_or_else(other)?;
    let comment = ahead.trim_end().strip_suffix("*/");
    let (_, comment) = (comment.and_then(|text| text.rsplit_once("/*"))).ok_or_else(other)?;
    let (body, _) = behind.split_once('}').ok_or_else(other)?;
    let body = uncommented(body)?;
    let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let named = |member: &str| {
        let member = member.split('[').next().unwrap_or_default().trim_end();
        member[member.rfind(|c| !name(c)).map_or(0, |at| at + 1)..].to_owned()
    };
    let members = body
        .split(';')
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let lacking = |member: &String| !comment.contains(&format!("`{member}`"));
    Ok(members.map(named).filter(lacking).collect())
}

fn listed(header: &str) -> Vec<(u16, String)> {
    let comment = header.split_once("Each row pairs a completion's wire `status` number");
    let comment = comment.and_then(|(_, behind)| behind.split_once("*/"));
    let row = |line: &str| {
        let mut words = line.trim_start_matches(" *").split_whitespace();
        let (number, name) = (words.next()?.parse().ok()?, words.next()?);
        let named = words.next().is_none() && name.chars().all(|c| c.is_ascii_alphabetic());
        named.then(|| (number, name.to_owned()))
    };
    comment.map_or_else(Vec::new, |(rows, _)| rows.lines().filter_map(row).collect())
}

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod interface {
    use std::fs;

    use super::{
        FIRST, FetchConfig, LADDER, LANGUAGES, LINES, SCRIPTS, UNGUARDED, agreed, compiled, copied,
        declared, exported, include, ladder, listed, paired, probe, program, scripted, shipped,
        unbudgeted, unnamed,
    };
    use kestrike::net::Status;

    /// The crate's root, as the checkout under test holds it: read where the
    /// header is read, so the rule judges the root of the library the other
    /// cases build.
    fn root() -> String {
        fs::read_to_string(shipped::crate_dir().join("src/lib.rs")).expect("the crate's root")
    }

    /// The first program's text, as the checkout under test holds it.
    fn first() -> String {
        let source = shipped::crate_dir().join("tests/header/first.c");
        fs::read_to_string(source).expect("the first program")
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
    /// start wrote its result's token. A record that passes every check
    /// ahead of its client's fetch boxes, which are one below the fetch
    /// window, returns the boxes' number, and so does the record whose
    /// client's boxes hold that window and are one more than the receive
    /// buffers the reserve leaves. A caller's
    /// first program, built the same two ways, starts from a whole record
    /// that names a mappings' file that does not stand, and its start
    /// answers the header's number of a refused `mappings`. That number is
    /// also the answer to a path of another form, ahead of the record's
    /// later checks, so the program runs a second time from a copy whose
    /// one defect is a budget of zero: its start answers the header's number
    /// of a refused `engine_bytes`, the last check a start makes ahead of a
    /// native step, which says that the record, its path's form among the
    /// rest, passed every check ahead of that one.
    #[test]
    fn a_c_and_a_cpp_program_link_the_shipped_library_and_read_the_header_s_numbers_back() {
        let library = shipped::library();
        for (compiler, language) in LANGUAGES {
            let printed = probe(library, compiler, &language, &program("probe"));
            assert_eq!(
                agreed(&printed, &LINES),
                Ok(()),
                "{compiler} printed {printed:?}"
            );
            let first = probe(library, compiler, &language, &program("first"));
            assert_eq!(
                agreed(&first, &FIRST),
                Ok(()),
                "{compiler}: the first program printed {first:?}; its start answers the thread's stage, \
                 and not the mappings' number, where the operating system refuses its polling thread, \
                 or refuses that thread the block of its three write signals, or that thread cannot be \
                 held to a CPU below the native environment's limit on a core's number, and this case \
                 needs a host where none of the three holds"
            );
            let unbudgeted = copied(library, compiler, &language, &unbudgeted(&self::first()));
            assert_eq!(
                agreed(&unbudgeted, &FIRST),
                Ok(()),
                "{compiler}: the first program with no budget printed {unbudgeted:?}"
            );
        }
    }

    /// A caller that names two endpoints in one slot starts as far as a host
    /// with no bound device lets a start go. The first program's copy whose
    /// record holds a second peer, a second client and both endpoints in its
    /// one slot, an owner and its standby, is built as C and as C++ against
    /// the shipped library. Its start answers the header's number of a
    /// refused `mappings`, the first program's own answer: the record of two
    /// endpoints passed every check a start makes ahead of a native step,
    /// those of its lists and of each client among them, and the start went
    /// on to read the mappings' file, which does not stand. The copy keeps
    /// the first program's path, whose form the first program's own run with
    /// no budget shows to pass. A library that takes one endpoint alone
    /// answers the copy the header's number of the `clients`. The rows of a
    /// started runtime are read on the lab's host pair alone; the cases of
    /// the boundary hold the rows' call over a record of two endpoints.
    #[test]
    fn a_first_program_of_two_endpoints_in_one_slot_passes_each_check_ahead_of_a_native_step() {
        let library = shipped::library();
        let paired = paired(&first());
        for (compiler, language) in LANGUAGES {
            let printed = copied(library, compiler, &language, &paired);
            assert_eq!(
                agreed(&printed, &FIRST),
                Ok(()),
                "{compiler}: the first program of two endpoints printed {printed:?}"
            );
        }
    }

    /// The first program keeps itself alive or ends as the header's table
    /// "When the process may end" asks, behind each answer of the start, of
    /// the get and of the stop that the stand-in scripts: [`SCRIPTS`] states
    /// each. Its start finds the four signals' actions at ignore, or the
    /// stand-in ends the run with a status of its own.
    #[test]
    fn the_first_program_stays_alive_or_ends_as_the_header_s_table_asks() {
        for ((script, status, names), run) in SCRIPTS.iter().zip(scripted(&first())) {
            let names = names.iter().map(|name| (*name).to_owned()).collect();
            assert_eq!(run, (Some(*status), names), "under {script:?}");
        }
    }

    /// Every exported item of the crate's root is one guarded call of the
    /// boundary function of its name, and the exported names are the calls
    /// the header declares, each with the header's names for its parameters
    /// in the header's order.
    #[test]
    fn the_root_holds_one_guarded_call_for_each_call_the_header_declares() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        let calls = declared(&header);
        assert!(!calls.is_empty(), "the header declares its calls");
        assert_eq!(exported(&root()), Ok(calls));
    }

    /// An export has one definition, whatever a build sets: a root that
    /// holds a second definition of an exported item under a build setting
    /// is of another form, whether the setting's attribute stands ahead of
    /// the item's `#[unsafe(no_mangle)]` or behind it. Ahead of the root's
    /// first item it ends the opening with more than the refusal; ahead of
    /// a later item it ends the item ahead with more than its one guarded
    /// call, and the refusal names that item, which the case reads from
    /// the root and not from a list of its own; behind the mark it opens
    /// the item's signature with other words
    /// than an export's. A root that took such a pair would export one type
    /// in the build the `abi` target reads and another in the release
    /// build.
    #[test]
    fn a_second_definition_of_an_export_under_a_build_setting_is_of_another_form() {
        let root = root();
        assert!(exported(&root).is_ok(), "the root is of the closed form");
        let mark = "#[unsafe(no_mangle)]\n";
        let settings = [
            "#[cfg(debug_assertions)]\n",
            "#[cfg(not(debug_assertions))]\n",
        ];
        let opening = "the root opens with more or less than";
        let item = "an exported item of another form: `";
        let behind =
            |name: &str| format!("{item}#[cfg(debug_assertions)] pub extern \"C\" fn {name}(");
        for name in ["kestrike_version", "kestrike_lent_release"] {
            let from = root.find(&format!("{mark}pub extern \"C\" fn {name}("));
            let from = from.unwrap_or_else(|| panic!("the root exports {name}"));
            let to = from + root[from..].find("\n}\n").expect("the item's end") + 3;
            let before = root[..from]
                .rfind(mark)
                .map(|at| &root[at + mark.len()..from]);
            let before = before.and_then(|item| item.split_inclusive('(').next());
            let ahead = before.map_or(opening.to_owned(), |signature| format!("{item}{signature}"));
            assert_eq!(before.is_none(), name == "kestrike_version", "{name}");
            let first = &root[from + mark.len()..to];
            let second = first.replacen("32 {\n", "64 {\n", 1);
            assert_ne!(second, first, "{name} answers a number of 32 bits");
            let [built, other] = settings;
            for (defect, planted, refusal) in [
                (
                    "the attribute ahead of the mark",
                    format!("{built}{mark}{first}{other}{mark}{second}"),
                    ahead,
                ),
                (
                    "the attribute behind the mark",
                    format!("{mark}{built}{first}{mark}{other}{second}"),
                    behind(name),
                ),
            ] {
                let planted = format!("{}{planted}{}", &root[..from], &root[to..]);
                let refused = exported(&planted).expect_err(defect);
                assert!(refused.starts_with(&refusal), "{name}, {defect}: {refused}");
            }
        }
    }

    /// The fetch ladder's four numbers in the header are the engine's own
    /// constants, as both compilers read them: the least retry time and
    /// resend count a start takes, and the two a product ships. A header
    /// from which a compiler takes another number than the engine holds
    /// fails here, so the engine stays the numbers' owner.
    #[test]
    fn the_header_s_fetch_ladder_numbers_are_the_engine_s_own() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        assert_eq!(ladder(&header), [Ok(()), Ok(())]);
    }

    #[test]
    fn each_member_of_a_put_is_named_in_the_comment_ahead_of_its_record() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        assert_eq!(unnamed(&header, "kestrike_put"), Ok(Vec::new()));
    }

    #[test]
    fn the_header_s_list_of_wire_statuses_is_the_engine_s_own() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        let engine = |number| Some((number, format!("{:?}", Status::from_wire(number)?)));
        let engine: Vec<(u16, String)> = (0..=u16::MAX).filter_map(engine).collect();
        assert_eq!(listed(&header), engine);
    }

    #[test]
    fn the_header_s_words_state_the_engine_s_least_resends_for_three_retry_times() {
        let header = fs::read_to_string(include().join("kestrike.h")).expect("the header");
        let least = FetchConfig::least_attempts;
        let counts = format!(
            " * {} resends at 1000 microseconds, {} at 3000, and {} from 16667 on.",
            least(1_000),
            least(3_000),
            least(16_667)
        );
        assert!(header.contains(&counts), "the header states `{counts}`");
        assert_eq!(
            (least(16_666), least(16_667), least(u64::MAX)),
            (4, 3, FetchConfig::MIN_ATTEMPTS),
            "16,667 microseconds is the first retry time that takes the least count"
        );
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
    /// another list of names, and so does a header whose prototype states
    /// two parameters in each other's place. A header
    /// that declares a call with white space ahead of its parameter list
    /// declares it all the same. A root with no refusal of a build whose
    /// panics do not unwind, or with a refusal of the aborting strategy
    /// alone, opens with less than the rule asks. A header whose constant
    /// of the fetch ladder is another number, is spelled with a leading
    /// zero, is not defined, or holds the engine's number only where no
    /// compiler reads it, is refused by both compilers under the ladder's
    /// checks, with the constant's name. The first program with one of its
    /// decisions taken out ends with another status than the header's table
    /// asks under the script that decision answers: the one with no hold
    /// behind a panicked start ends with 0 there, the one that takes a
    /// contained start for a refusal ends with 0 behind one, the one that ends
    /// behind a stop that did not answer `KESTRIKE_OK` ends with 0 behind a
    /// panicked stop, the one that reads no stage of the stop's report ends
    /// with 0 behind a stop that returned on a containment's notice, and each
    /// of the four that set no action of one
    /// of `SIGPIPE`, `SIGXFSZ`, `SIGTERM` and `SIGINT` begins with its
    /// signal ignored, as every run does, and ends with the stand-in's
    /// status all the same. The copy with no budget of a first program whose
    /// mappings' path counts its NUL prints two numbers that differ.
    /// `unnamed` counts a member name only in the comment preceding
    /// `kestrike_put`.
    /// Renaming a header status row changes the name `listed` reads from that
    /// row.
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
        let last = LINES[LINES.len() - 1];
        let short = printed.replacen(&format!("{last} 1 1\n"), "", 1);
        let lacking = Err(format!("the probe printed no line `{last}`"));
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
        let planted =
            |calls: &[super::Call]| calls.iter().any(|(name, _)| name == "kestrike_planted");
        assert!(planted(&exports));
        assert_ne!(exports, declared(&header));
        // A prototype whose two parameters of one type stand in each other's place declares another list than the root's.
        let ordered = "uint64_t low, uint64_t high, uint64_t intended_us,";
        assert!(header.contains(ordered), "the header states `{ordered}`");
        let swapped = header.replacen(
            ordered,
            "uint64_t high, uint64_t low, uint64_t intended_us,",
            1,
        );
        assert_eq!(exported(&root), Ok(declared(&header)));
        assert_ne!(exported(&root), Ok(declared(&swapped)));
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
            assert!(
                planted(&calls),
                "a call declared as `{spaced}` is a call of the header"
            );
        }

        let (name, engine) = LADDER[1];
        let stated = format!("#define {name} {engine}");
        assert!(header.contains(&stated), "the header states `{stated}`");
        let other = format!("#define {name} {}", engine + 1);
        for (defect, planted) in [
            ("another number", other.clone()),
            ("no definition", String::new()),
            ("a leading zero", format!("#define {name} 0{engine}")),
            (
                "the engine's number where no compiler reads it",
                format!("#if 0\n{stated}\n#endif\n{other}"),
            ),
        ] {
            for refused in ladder(&header.replacen(&stated, &planted, 1)) {
                let refused = refused.expect_err(defect);
                assert!(refused.contains(name), "{defect}: {refused}");
            }
        }

        // The first program with one of its decisions taken out, each under the script that decision answers: the status is the one a program without it gives, and not the one the table asks.
        let first = first();
        let plants = [
            (
                "\tif (answer == KESTRIKE_START_CONTAINED || answer == KESTRIKE_PANICKED)\n\t\tstay_alive();\n",
                "",
                0,
                0,
            ),
            ("answer == KESTRIKE_START_CONTAINED || ", "", 16, 0),
            (
                "\tif (answer != KESTRIKE_OK || report.stages_present == KESTRIKE_PRESENT)\n\t\tstay_alive();\n",
                "\tif (answer != KESTRIKE_OK || report.stages_present == KESTRIKE_PRESENT)\n\t\treturn failed;\n",
                4,
                0,
            ),
            (" || report.stages_present == KESTRIKE_PRESENT", "", 17, 0),
            ("signal(SIGPIPE, SIG_IGN) == SIG_ERR", "0", 2, UNGUARDED),
            ("signal(SIGXFSZ, SIG_IGN) == SIG_ERR", "0", 2, UNGUARDED),
            ("signal(SIGTERM, SIG_IGN) == SIG_ERR", "0", 2, UNGUARDED),
            ("signal(SIGINT, SIG_IGN) == SIG_ERR", "0", 2, UNGUARDED),
            (
                "\t\tprintf(\"get-cause %u\\n\", (unsigned)submitted.cause);\n\t\treturn 0;\n",
                "\t\treturn 1;\n",
                3,
                0,
            ),
        ];
        for (decision, without, script, status) in plants {
            assert!(
                first.contains(decision),
                "the first program holds `{decision}`"
            );
            assert_ne!(
                SCRIPTS[script].1, status,
                "`{decision}` decides script {script}"
            );
            let planted = scripted(&first.replacen(decision, without, 1));
            assert_eq!(planted[script].0, Some(status), "without `{decision}`");
        }

        // The first program whose mappings' path counts its terminating NUL: the path's form is refused under the number of `mappings` ahead of the budget's check, so the copy with no budget prints two numbers that differ.
        let length = "(uint32_t)(sizeof mappings - 1)";
        assert!(
            first.contains(length),
            "the first program states `{length}`"
        );
        let counted = first.replacen(length, "(uint32_t)(sizeof mappings)", 1);
        let (compiler, language) = LANGUAGES[0];
        let printed = copied(
            shipped::library(),
            compiler,
            &language,
            &unbudgeted(&counted),
        );
        assert!(agreed(&printed, &FIRST).is_err(), "{printed:?}");

        let last = "\tuint32_t ttl_ms;\n} kestrike_put;";
        assert!(header.contains(last), "the header states `{last}`");
        assert!(header.contains("`held`"), "a comment names `held`");
        let more = header.replacen(
            last,
            "\tuint32_t ttl_ms;\n\tuint32_t held;\n} kestrike_put;",
            1,
        );
        assert_eq!(unnamed(&more, "kestrike_put"), Ok(vec!["held".to_owned()]));

        let row = " *    3  Contended\n";
        assert!(header.contains(row), "the header states `{row}`");
        let renamed = listed(&header.replacen(row, " *    3  Planted\n", 1));
        assert_eq!(renamed.get(2), Some(&(3, "Planted".to_owned())));
    }
}
