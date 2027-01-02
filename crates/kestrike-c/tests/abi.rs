//! The ABI test of the C interface: every struct of `include/kestrike.h` has
//! one layout in Rust, in C and in C++, and the library that ships defines
//! the committed names as its dynamic symbols and no other.
//!
//! Two pins carry the test. The layout pin compiles `abi/probe.c` with the
//! host's `cc` and `c++`, runs both and holds the rows they print, a struct's
//! size and alignment and each member's offset and width, equal to the rows
//! the boundary's Rust types give and, on aarch64, to the committed rows of
//! `abi/layout.aarch64`; on another target it compares Rust with the two
//! compilers alone. A coverage case reads the header's text and requires a
//! committed row for every struct and member, each member's under its type,
//! on every target. The symbol pin reads `nm -D --defined-only` of one copy
//! of the library [`shipped::library`] builds and holds the names equal to
//! [`EXPORTS`] in both directions, each under [`PREFIX`]. It prints the
//! SHA-256 of that copy, and the flag's case reads the `(FLAGS_1)` line of
//! `readelf -d` of the same copy, loads it from a C host, closes the handle
//! and finds it still mapped.
//!
//! Beside the pins stands the table of values: every number the header
//! defines, [`VALUES`], and every call's types, [`CALLS`], each read by both
//! compilers and, but for the rows of [`LITERAL`], by Rust. The interface's
//! generation, the table's `KESTRIKE_ABI_VERSION`, moves in every change
//! that moves a committed row, a row of the table or the list. No case here
//! enforces that rule: the cases hold the table's number, 6, equal to the
//! boundary's constant, the header's, its initializer's second head word and
//! the version call's answer, and they pass a change that moves a row and
//! not the number. The controls plant a defect for each check and show
//! that it then fails, and [`pins::PLANTS`] names three stored patches, each
//! beside the case that reads it red.
//!
//! The header, the probe, the committed rows and the plants are read from
//! the checkout under test at run time. The Rust readings are the ones
//! compiled into this target: the boundary's records, each held to a C
//! representation by the lint its row denies, and the crate's root,
//! [`root`], this target's own build of the exported items.
//!
//! This target's own build is not the release build, so its Rust readings
//! do not measure the library that ships. On AArch64 Linux the cache crate holds
//! the committed rows itself: its file `boundary/layout.rs` states them as
//! constant items, which each build of that crate for that system evaluates, the
//! release build of the library among them. There a build in which a
//! record's size, its alignment, a member's offset or a member's width is
//! another than its committed row does not compile. A case here holds that
//! file, behind its text, to the committed rows byte for byte, and the
//! boundary's root to its one line for the module; the layout pin asks for
//! the shipped library ahead of its own readings, so a run of it alone
//! starts that release build; and the case of [`pins::EXCHANGED`], one more
//! stored patch, builds a copy of the crate in which two members of a
//! record change places in a build without debug assertions alone and
//! reads that build stop at the member's row. A member's type, the
//! header's text, each value of the table and each call's type stay this
//! target's own readings: no assertion of the release build holds them.
//! The root is one text for each build, and the `header` target's rule of
//! its form refuses an exported item under an attribute, so the root
//! holds no second definition of an export for a build setting to choose
//! in the place of the one this target types.
//!
//! The symbol pin's readings are of one copy of the shipped library, which
//! this target makes in a directory of its own: the digest, the two
//! listings and the host's loads. That copy stands in for no reading of
//! the file where the build left it: the table's probe is linked against
//! the file [`shipped::library`] names, in its place, and the helper holds
//! the probe to that file by the name it needs and by the file its loader
//! maps, which a case here holds.
//!
//! The cases need `cc`, `c++`, `nm`, `readelf`, `sha256sum` and `git` beside
//! the native install, and have no skip: a host without one of them fails
//! the case that starts it, with the tool's name in the failure.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

mod digest;
mod languages;
#[path = "../src/lib.rs"]
mod root;
mod shipped;

use std::fmt::Debug;
use std::fs;
use std::io::ErrorKind;
use std::mem::offset_of;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use kestrike::native::hosted::boundary;
use kestrike::native::hosted::{
    ConfigError as Field, Controller, Failure, Handle, KeyFunction, Outcome, PrincipalKey, Refusal,
    Rekeyed, Stage, StageRefusal, StartError, Supervision,
};
use kestrike::native::{EndpointError, ReleaseReport, ReleaseStage, Stage as Up};
use kestrike::net::{
    EndpointConfigError, EntropyError, FetchBoxesError, FetchConfig, FetchLadderError,
    PacketPoolError, SessionState,
};
use kestrike::storage::{BufferConfigError, EngineBudgetExceeded, HugepageSize, PoolKind};
use languages::{LANGUAGES, STRICT, compiled, include, uncommented};

/// One row of a layout: a struct's name with its size and alignment, or a
/// struct's name and a member's with the member's offset and width, in bytes.
type Row = (String, Option<String>, usize, usize);

/// Whether `word` is a name as the header writes its structs, members and
/// types: lower-case letters, digits and underscores.
fn named(word: &str) -> bool {
    let letter = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
    !word.is_empty() && word.bytes().all(letter)
}

/// The number `word` writes in decimal digits alone, with no sign and no
/// leading zero.
fn number(word: &str) -> Option<usize> {
    let plain = word.bytes().all(|byte| byte.is_ascii_digit());
    let plain = plain && (word == "0" || !word.starts_with('0'));
    plain.then(|| word.parse().ok()).flatten()
}

/// Reads `table` through the rows' one closed form, `struct <name> size
/// <bytes> alignment <bytes>` and, behind its struct's row, `field <struct>
/// <member> offset <bytes> width <bytes>`, which a committed row closes
/// with `type` and the member's type as the header spells it; names the
/// first line of another form. Beside the rows stand the structs they lay
/// out, each member under its type and name where its row holds the type
/// and under its name alone where not.
fn rows(table: &str) -> Result<(Vec<Row>, Structs), String> {
    let (mut rows, mut structs): (Vec<Row>, Structs) = Default::default();
    for line in table.lines() {
        let typed = line.split_once(" type ");
        let (row, kind) = typed.map_or((line, None), |(row, kind)| (row, Some(kind)));
        let words: Vec<&str> = row.split(' ').collect();
        let spelled = kind.is_none_or(|kind| !kind.split(' ').any(str::is_empty));
        let row = match words[..] {
            ["struct", record, "size", size, "alignment", alignment]
                if named(record) && kind.is_none() =>
            {
                structs.push((record.to_owned(), Vec::new()));
                number(size)
                    .zip(number(alignment))
                    .map(|(size, alignment)| (record.to_owned(), None, size, alignment))
            }
            ["field", record, member, "offset", offset, "width", width]
                if named(member) && spelled =>
            {
                let typed = kind.map_or(member.to_owned(), |kind| format!("{kind} {member}"));
                let own = structs.last_mut().filter(|own| own.0 == record);
                let placed = own.zip(number(offset).zip(number(width)));
                placed.map(|(own, (offset, width))| {
                    own.1.push(typed);
                    (record.to_owned(), Some(member.to_owned()), offset, width)
                })
            }
            _ => None,
        };
        rows.push(row.ok_or_else(|| format!("a line of another form: `{line}`"))?);
    }
    Ok((rows, structs))
}

/// The width of the member that the given function borrows from its record
/// and the header's spelling of its type: the member's own, with no type
/// named beside it.
fn own<Record, Member: Spelled>(_: fn(&Record) -> &Member) -> (usize, String) {
    (size_of::<Member>(), Member::spelled())
}

/// Adds to `$rows` the row of the Rust record `$record` under its struct's
/// name in the header, and behind it a row for each member named; and, to
/// its second list, the record with each member's type and name as the
/// header spells them. The pattern names every member and no rest, so a
/// later member of the record stops the build here until its row stands;
/// it stands in a C function that takes the record by value, under the
/// lint that refuses one without a C representation.
macro_rules! record {
    ($rows:ident, $name:literal, $record:path: $($member:ident)*) => {
        const _: () = {
            #[deny(improper_ctypes_definitions)]
            extern "C" fn _held($record { $($member: _),* }: $record) {}
        };
        let sized = (size_of::<$record>(), align_of::<$record>());
        $rows.0.push(($name.to_owned(), None, sized.0, sized.1));
        let mut typed = Vec::new();
        $(
            let member = stringify!($member);
            let placed = offset_of!($record, $member);
            let (wide, kind) = own(|record: &$record| &record.$member);
            $rows.0.push(($name.to_owned(), Some(member.to_owned()), placed, wide));
            typed.push(format!("{kind} {member}"));
        )*
        $rows.1.push(($name.to_owned(), typed));
    };
}

/// The structs of the header, each with its members in order.
type Structs = Vec<(String, Vec<String>)>;

/// The layout of every record of the boundary, as this build's Rust lays it
/// out, in the header's order; and the records with each member's type and
/// name, as the header spells the Rust member's type.
fn rust() -> (Vec<Row>, Structs) {
    let mut rows: (Vec<Row>, Structs) = Default::default();
    record!(rows, "kestrike_pool", boundary::Pool: kind count buffer_len);
    record!(rows, "kestrike_peer", boundary::Peer: address port);
    record!(rows, "kestrike_client", boundary::Client:
        fetch_retry_us upload_retry_us bootstrap_retry_us endpoint principal slots window
        fetch_attempts fetch_window fetch_boxes upload_attempts bootstrap_attempts batch);
    record!(rows, "kestrike_slot", boundary::Slot: endpoints endpoints_count shard);
    record!(rows, "kestrike_config", boundary::Config:
        size version pools nodes peers hugepage_dir mappings key clients slots
        controller_endpoint batch recovery_us teardown_us engine_bytes idle_sleep_us
        backoff_ceiling_us silence_floor_us pools_count nodes_count peers_count
        hugepage_dir_len mappings_len clients_count slots_count page reserve descriptors
        no_iommu principal key_epoch entries metadata_cap body_cap key_function supervisor
        controller_endpoint_len controller_requests controller_acknowledgements port);
    record!(rows, "kestrike_runtime_token", boundary::RuntimeToken: slot generation);
    record!(rows, "kestrike_handle_token", boundary::HandleToken: slot generation);
    record!(rows, "kestrike_start_result", boundary::StartResult:
        runtime held_present held_count held);
    record!(rows, "kestrike_stop_report", boundary::StopReport:
        outcome_present held_present held stages_present stages_count stages outcome);
    record!(rows, "kestrike_counters_record", boundary::CountersRecord:
        entries_in_use busy late_results fetch_get_retries fetch_ack_retries fetch_gap_acks
        fetch_parked_answers fetch_reordered fetch_dropped fetch_data_pressure fetch_complete
        fetch_missing fetch_pressure fetch_failed fetch_incomplete fetch_timed_out
        fetch_cancelled fetch_session_ended fetch_gets_per_datagram fetch_first_send_us
        fetch_first_sends refusals_no_session refusals_receive_pressure
        refusals_request_pressure refusals_unrouted strangers rekeys_decided fetch_present
        refusals_present key_epoch);
    record!(rows, "kestrike_peer_row", boundary::PeerRow:
        activations tenure_generation slot admitted fault_present fault state active_present
        shard tenure_epoch owner_nonce tenure_host);
    record!(rows, "kestrike_ticket", boundary::Ticket: entry generation);
    record!(rows, "kestrike_loan_token", boundary::LoanToken: slot generation);
    record!(rows, "kestrike_submit_result", boundary::SubmitResult:
        ticket attempted_us ticket_present cause);
    record!(rows, "kestrike_lend_result", boundary::LendResult:
        loan attempted_us loan_present cause);
    record!(rows, "kestrike_put", boundary::Put:
        key version intended_us deadline_us metadata_len body_len ttl_ms);
    record!(rows, "kestrike_completion", boundary::Completion:
        bytes allocation intended_us attempted_us admitted_us decided_us end_us metadata_len
        body_len endpoint status_present endpoint_present allocation_present admitted_present
        status outcome);
    record!(rows, "kestrike_taken", boundary::Taken: completion state);
    record!(rows, "kestrike_rekey_result", boundary::RekeyResult:
        decision result cause_present decision_present cause);
    rows
}

/// Holds `read`, the rows `reader` gives, equal to `rows` row for row, and
/// names the first row at which the two differ.
fn alike(reader: &str, read: &[Row], rows: &[Row]) -> Result<(), String> {
    let differ = (0..read.len().max(rows.len())).find(|&at| read.get(at) != rows.get(at));
    differ.map_or(Ok(()), |at| {
        let (read, row) = (read.get(at), rows.get(at));
        Err(format!(
            "{reader} reads {read:?} where Rust lays out {row:?}"
        ))
    })
}

/// The source of the layout probe in the checkout under test.
fn probe() -> PathBuf {
    shipped::crate_dir().join("tests/abi/probe.c")
}

/// What the program at `source` prints: compiled with `compiler` under
/// `language`'s words, [`STRICT`] and `more`, with the header's directory
/// named, into a directory of this call's own, and run with `arguments`
/// from an empty environment.
fn printed(
    compiler: &str,
    language: &[&str],
    more: &[&str],
    source: &Path,
    arguments: &[&Path],
) -> String {
    let own = shipped::own_dir("abi");
    let binary = own.join("program");
    let mut compile = Command::new(compiler);
    compile.args(language).args(STRICT).arg("-I").arg(include());
    shipped::output(compile.arg(source).arg("-o").arg(&binary).args(more));
    let printed = shipped::output(Command::new(&binary).args(arguments).env_clear());
    fs::remove_dir_all(&own).expect("the program's directory is removed");
    printed
}

/// The header's text in the checkout under test.
fn header() -> String {
    fs::read_to_string(include().join("kestrike.h")).expect("the header")
}

/// The type and the name of the member `text` declares, as `<type> <name>`,
/// where it is of the one closed form: a type's one word, `const` ahead of
/// it or not, and a name, which a `*` may stand ahead of and a count in
/// brackets behind. A pointer's type is spelled `<type> *` and an array's
/// `<type>[<count>]`.
fn member(text: &str) -> Result<String, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let spelled = match words[..] {
        [kind, declared] | ["const", kind, declared] if named(kind) => {
            let kind = words[..words.len() - 1].join(" ");
            let (star, name) = match declared.strip_prefix('*') {
                Some(name) => (" *", name),
                None => ("", declared),
            };
            let counted = |count: &str| count.strip_suffix(']').and_then(number);
            let (name, count) = match name.split_once('[') {
                Some((name, count)) => (name, counted(count).map(|count| format!("[{count}]"))),
                None => (name, Some(String::new())),
            };
            let count = count.filter(|_| named(name));
            count.map(|count| format!("{kind}{star}{count} {name}"))
        }
        _ => None,
    };
    spelled.ok_or_else(|| format!("a member of another form: `{text}`"))
}

/// The structs `header` declares, each with its members' types and names,
/// in the header's order, read through one closed form: `typedef struct
/// <name> {`, members of [`member`]'s form, and `} <name>;`. Names the first
/// struct or member of another form and, outside the structs, the first
/// statement of another form than the text there has: its directives, each
/// with the lines it continues on, which [`stated`] reads; the two lines of
/// the linkage block; and a prototype of a name of [`EXPORTS`].
fn declared(header: &str) -> Result<Structs, String> {
    let code = uncommented(header)?;
    let mut pieces = code.split("typedef struct ");
    let mut outside = vec![pieces.next().unwrap_or_default()];
    let mut structs = Vec::new();
    for piece in pieces {
        let opening = piece.lines().next().unwrap_or_default();
        let other = || format!("a struct of another form: `{opening}`");
        let (name, rest) = piece.split_once(" {\n").ok_or_else(other)?;
        let (body, behind) = rest.split_once('}').ok_or_else(other)?;
        let behind = behind.strip_prefix(&format!(" {name};"));
        outside.push(behind.filter(|_| named(name)).ok_or_else(other)?);
        let stated = |text: &&str| !text.is_empty();
        let members = body.split(';').map(str::trim).filter(stated).map(member);
        structs.push((name.to_owned(), members.collect::<Result<_, _>>()?));
    }
    let mut continued = false;
    let code = outside.join("\n");
    let statements = code.lines().filter(|line| {
        let directive = continued || line.trim_start().starts_with('#');
        continued = directive && line.ends_with('\\');
        !directive && !["extern \"C\" {", "}"].contains(line)
    });
    let words: Vec<&str> = statements.flat_map(str::split_whitespace).collect();
    let text = words.join(" ");
    let other = text.split(';').map(str::trim).find(|statement| {
        let call = statement.strip_suffix(')');
        let call = call.and_then(|call| call.split_once('('));
        let call = call.filter(|(_, list)| !list.contains(['(', ')']));
        let call = call.and_then(|(ahead, _)| ahead.split_once(' '));
        let exported = call.is_some_and(|(result, name)| named(result) && EXPORTS.contains(&name));
        !(statement.is_empty() || exported)
    });
    let other = other.map(|other| format!("a statement of another form: `{other}`"));
    other.map_or(Ok(structs), Err)
}

/// The committed list of the names the shipped library defines as dynamic
/// symbols: the settled list, in the order of their bytes.
const EXPORTS: [&str; 18] = [
    "kestrike_cancel",
    "kestrike_completion_release",
    "kestrike_counters",
    "kestrike_counters_peers",
    "kestrike_get",
    "kestrike_handle",
    "kestrike_invalidate",
    "kestrike_lend",
    "kestrike_lent_put",
    "kestrike_lent_release",
    "kestrike_lent_write",
    "kestrike_now_us",
    "kestrike_rekey",
    "kestrike_start",
    "kestrike_stop",
    "kestrike_take",
    "kestrike_version",
    "kestrike_wait",
];

/// The prefix every exported name opens with.
const PREFIX: &str = "kestrike_";

/// The names `listing`, `nm -D --defined-only`'s listing of an object,
/// defines, in the listing's order, read through the one closed form of a
/// line: an address of sixteen hexadecimal digits, one letter of a symbol's
/// type and a name. Names the first line of another form.
fn defined(listing: &str) -> Result<Vec<&str>, String> {
    fn name(line: &str) -> Result<&str, String> {
        let words: Vec<&str> = line.split(' ').collect();
        let address = |word: &str| word.len() == 16 && word.bytes().all(|b| b.is_ascii_hexdigit());
        let kind = |word: &str| word.len() == 1 && word.bytes().all(|b| b.is_ascii_alphabetic());
        match words[..] {
            [at, of, name] if address(at) && kind(of) && !name.is_empty() => Ok(name),
            _ => Err(format!("a line of another form: `{line}`")),
        }
    }
    listing.lines().map(name).collect()
}

/// Holds `names`, the names an object defines, equal to `list` in both
/// directions and each name to [`PREFIX`]: names what the object defines
/// beside the list, what of the list it lacks, and what stands outside the
/// prefix.
fn exported(names: &[&str], list: &[&str]) -> Result<(), String> {
    let beside: Vec<_> = names.iter().filter(|name| !list.contains(name)).collect();
    let lacked: Vec<_> = list.iter().filter(|name| !names.contains(name)).collect();
    let outside: Vec<_> = (names.iter().chain(list))
        .filter(|name| !name.starts_with(PREFIX))
        .collect();
    let once = names.len() == list.len();
    match beside.is_empty() && lacked.is_empty() && outside.is_empty() && once {
        true => Ok(()),
        false => Err(format!(
            "the object defines {beside:?} beside the list and lacks {lacked:?} of it; {outside:?} stand outside `{PREFIX}`; it defines {} names for the list's {}",
            names.len(),
            list.len()
        )),
    }
}

/// What `tool` prints for `object` under `flags`, in the C locale.
fn listing(tool: &str, flags: &[&str], object: &Path) -> String {
    shipped::output(
        Command::new(tool)
            .args(flags)
            .arg(object)
            .env("LC_ALL", "C"),
    )
}

/// One reading of the shared object at `object`, taken from one copy of its
/// file in a directory of the call's own: the copy's SHA-256, what `nm -D
/// --defined-only` and `readelf -d` list for it, and what the C host prints
/// of it. One object so stands behind all four, whatever is written at
/// `object` behind the copy, which is where `meanwhile` runs.
fn reading(object: &Path, meanwhile: impl FnOnce()) -> [String; 4] {
    let own = shipped::own_dir("abi");
    let copy = own.join("libkestrike_c.so");
    fs::copy(object, &copy).expect("the object is copied");
    meanwhile();
    let symbols = listing("nm", &["-D", "--defined-only"], &copy);
    let dynamic = listing("readelf", &["-d"], &copy);
    let read = [digest::sha256(&copy), symbols, dynamic, hosted(&copy)];
    fs::remove_dir_all(&own).expect("the copy's directory is removed");
    read
}

/// The shipped library's one reading, taken on the first call of the
/// process: its digest, its two listings and the host's lines. Each call
/// prints the digest.
fn object() -> &'static [String; 4] {
    static READ: OnceLock<[String; 4]> = OnceLock::new();
    let read = READ.get_or_init(|| reading(shipped::library(), || ()));
    println!("sha256 {} of the shipped library", read[0]);
    read
}

/// Whether `dynamic`, `readelf -d`'s listing of a shared object, holds the
/// flag that keeps the object loaded until its process exits: a line whose
/// second field is the tag `(FLAGS_1)`, with the word `NODELETE` behind it.
fn kept(dynamic: &str) -> bool {
    dynamic.lines().any(|line| {
        let mut words = line.split_whitespace().skip(1);
        words.next() == Some("(FLAGS_1)") && words.any(|word| word == "NODELETE")
    })
}

/// What the C host `abi/host.c` prints of `object`, a shared object that
/// defines `kestrike_version`: the answer of its close of the first load's
/// handle, whether its map still names the object behind that close, and
/// whether a second load gives the first one's handle and address.
fn hosted(object: &Path) -> String {
    let (compiler, language) = LANGUAGES[0];
    let host = shipped::crate_dir().join("tests/abi/host.c");
    let object = fs::canonicalize(object).expect("the object's own path");
    printed(compiler, &language, &["-ldl"], &host, &[&object])
}

/// One row of the table of values: a name the header defines, its committed
/// number and, where a Rust item of the library holds the number, that
/// item's reading of it. Both compilers read every row from the header; a
/// row with no Rust reading stands on its literal and the two compilers.
type Value = (&'static str, i128, Option<fn() -> i128>);

/// `number` as the table holds numbers.
fn read<Number: TryInto<i128, Error: Debug>>(number: Number) -> i128 {
    number.try_into().expect("a number of the interface")
}

/// The number a start returns for a configuration refused as `refused`.
fn field(refused: Field) -> i32 {
    boundary::start_error(&StartError::Config(refused))
}

/// The number a start returns for a refusal at `stage`, with a cause and a
/// release no number reads.
fn stage(stage: Stage) -> i32 {
    let refusal = StageRefusal {
        stage,
        cause: Failure::Spawn(ErrorKind::Other),
        release: Ok(ReleaseReport::default()),
        times: Vec::new(),
    };
    boundary::start_error(&StartError::Stage(Box::new(refusal)))
}

/// The number a start returns for a refusal at the stage `of` the bring-up.
fn up(of: Up) -> i32 {
    stage(Stage::Dataplane(of))
}

/// The length of the object key that `_`, the hosted handle's get, takes.
fn keyed<Answer, const LEN: usize>(_: fn(&Handle, [u8; LEN], u64, u64) -> Answer) -> usize {
    LEN
}

/// A budget's refusal no number reads.
const SHORT: EngineBudgetExceeded = EngineBudgetExceeded {
    limit: 0,
    used: 0,
    requested: 1,
};

/// The number of the controller supervisor, over a channel no number reads:
/// no endpoint's id, and the null device as both of its files.
fn controller() -> u32 {
    let null = || fs::File::open("/dev/null").expect("the null device opens");
    boundary::supervisor(&Supervision::Controller(Controller {
        endpoint: String::new(),
        requests: null().into(),
        acknowledgements: null().into(),
    }))
}

/// The rows of [`VALUES`]: `<name> = <number>;` for a row of the literal and
/// the compilers alone, and `<name> = <number>, <Rust reading>;` otherwise.
macro_rules! values {
    ($($name:ident = $number:literal $(, $rust:expr)?;)*) => {
        &[$((stringify!($name), $number, values!(@rust $($rust)?))),*]
    };
    (@rust) => { None };
    (@rust $rust:expr) => { Some(|| read($rust)) };
}

/// The table of values: every number the header defines, in the header's
/// order. Zero is the number of `KESTRIKE_OK` alone: no presence member and
/// no enumeration holds it. The rows of [`LITERAL`] stand on their literals
/// and the two compilers.
const VALUES: &[Value] = values! {
    KESTRIKE_ABI_VERSION = 6, boundary::VERSION;
    KESTRIKE_OK = 0, boundary::OK;
    KESTRIKE_REFUSED = 1, boundary::REFUSED;
    KESTRIKE_PANICKED = 2, boundary::PANICKED;
    KESTRIKE_START_STARTED = 3, boundary::start_error(&StartError::Started);
    KESTRIKE_START_CONTAINED = 4,
        boundary::start_error(&StartError::Contained { held: Vec::new() });
    KESTRIKE_START_CONFIG_RECORD = 100, boundary::START_CONFIG_RECORD;
    KESTRIKE_START_CONFIG_DATAPLANE_NODES = 101,
        field(Field::Arena(BufferConfigError::EmptyNodeMask));
    KESTRIKE_START_CONFIG_DATAPLANE_POOLS = 102, field(Field::Sources);
    KESTRIKE_START_CONFIG_DATAPLANE_RECOVERY = 103, field(Field::Recovery);
    KESTRIKE_START_CONFIG_DATAPLANE_TEARDOWN = 104, field(Field::Teardown);
    KESTRIKE_START_CONFIG_DATAPLANE_PORT = 105, field(Field::Port);
    KESTRIKE_START_CONFIG_DATAPLANE_PEERS = 106, field(Field::Peers);
    KESTRIKE_START_CONFIG_DATAPLANE_HUGEPAGE_DIR = 107, field(Field::HugepageDir);
    KESTRIKE_START_CONFIG_DATAPLANE_BATCH = 108, field(Field::DataplaneBatch);
    KESTRIKE_START_CONFIG_MAPPINGS = 109, field(Field::Mappings(String::new()));
    KESTRIKE_START_CONFIG_CLIENTS = 110, field(Field::Clients);
    KESTRIKE_START_CONFIG_PRINCIPAL = 111, field(Field::Principal);
    KESTRIKE_START_CONFIG_CLIENTS_BATCH = 112, field(Field::Batch);
    KESTRIKE_START_CONFIG_DATAPLANE_RESERVE = 113,
        field(Field::Endpoint(EndpointConfigError::Receive(PacketPoolError::Reserve)));
    KESTRIKE_START_CONFIG_CLIENTS_CAPS = 114, field(Field::Caps);
    KESTRIKE_START_CONFIG_CLIENTS_FETCH_RETRY_US = 115,
        field(Field::FetchLadder(FetchLadderError::RetryUs { found: 0 }));
    KESTRIKE_START_CONFIG_CLIENTS_FETCH_ATTEMPTS = 116,
        field(Field::FetchLadder(FetchLadderError::Attempts {
            found: 0,
            retry_us: 0,
            least: 0,
        }));
    KESTRIKE_START_CONFIG_CLIENTS_BOOTSTRAP_ATTEMPTS = 117, field(Field::BootstrapAttempts);
    KESTRIKE_START_CONFIG_CLIENTS_BOOTSTRAP_RETRY_US = 118, field(Field::BootstrapRetry);
    KESTRIKE_START_CONFIG_BACKOFF_CEILING_US = 119, field(Field::BackoffCeiling);
    KESTRIKE_START_CONFIG_SILENCE_FLOOR_US = 120, field(Field::SilenceFloor);
    KESTRIKE_START_CONFIG_BODY_CAP = 121, field(Field::EntryRoom);
    KESTRIKE_START_CONFIG_ENTRIES = 122, field(Field::Entries);
    KESTRIKE_START_CONFIG_DATAPLANE_ENGINE_BYTES = 123,
        field(Field::EngineBytes { exceeded: SHORT, part: "entries" });
    KESTRIKE_START_CONFIG_SLOTS = 124, field(Field::Slots);
    KESTRIKE_START_CONFIG_SUPERVISOR = 125, field(Field::Supervisor(EndpointError::Empty));
    KESTRIKE_START_CONFIG_CLIENTS_FETCH_BOXES = 126,
        field(Field::FetchBoxes(FetchBoxesError { found: 0, window: 1 }));
    KESTRIKE_START_STAGE_THREAD = 200, stage(Stage::Thread);
    KESTRIKE_START_STAGE_ARENA = 201, up(Up::Arena);
    KESTRIKE_START_STAGE_ENVIRONMENT = 202, up(Up::Environment);
    KESTRIKE_START_STAGE_REGISTRATION = 203, up(Up::Registration);
    KESTRIKE_START_STAGE_CALLER_ATTACH = 204, up(Up::CallerAttach);
    KESTRIKE_START_STAGE_PORT_ATTACH = 205, up(Up::PortAttach);
    KESTRIKE_START_STAGE_MAP = 206, up(Up::Map);
    KESTRIKE_START_STAGE_VERIFY = 207, up(Up::Verify);
    KESTRIKE_START_STAGE_CALLER_CHECK = 208, up(Up::CallerCheck);
    KESTRIKE_START_STAGE_VIEW = 209, up(Up::View);
    KESTRIKE_START_STAGE_HEADER_POOL = 210, up(Up::HeaderPool);
    KESTRIKE_START_STAGE_PAYLOAD_POOL = 211, up(Up::PayloadPool);
    KESTRIKE_START_STAGE_RECEIVE_POOL = 212, up(Up::ReceivePool);
    KESTRIKE_START_STAGE_PORT_START = 213, up(Up::PortStart);
    KESTRIKE_START_STAGE_STATIONS = 214, up(Up::Stations);
    KESTRIKE_START_STAGE_WIRE = 215, up(Up::Wire);
    KESTRIKE_START_STAGE_BURST = 216, up(Up::Burst);
    KESTRIKE_START_STAGE_MEMORY = 217, stage(Stage::Memory);
    KESTRIKE_START_STAGE_DRIVER = 218, stage(Stage::Driver);
    KESTRIKE_ABSENT = 1, boundary::presence(false);
    KESTRIKE_PRESENT = 2, boundary::presence(true);
    KESTRIKE_OUTCOME_COMPLETE = 1, boundary::outcome(Outcome::Complete);
    KESTRIKE_OUTCOME_MISSING = 2, boundary::outcome(Outcome::Missing);
    KESTRIKE_OUTCOME_PUBLISHED = 3, boundary::outcome(Outcome::Published);
    KESTRIKE_OUTCOME_ACKNOWLEDGED = 4, boundary::outcome(Outcome::Acknowledged);
    KESTRIKE_OUTCOME_NOT_STARTED = 5, boundary::outcome(Outcome::NotStarted);
    KESTRIKE_OUTCOME_FAILED = 6, boundary::outcome(Outcome::Failed);
    KESTRIKE_OUTCOME_PRESSURE = 7, boundary::outcome(Outcome::Pressure);
    KESTRIKE_OUTCOME_UNKNOWN = 8, boundary::outcome(Outcome::Unknown);
    KESTRIKE_OUTCOME_OWNER_UNAVAILABLE = 9, boundary::outcome(Outcome::OwnerUnavailable);
    KESTRIKE_OUTCOME_EXPIRED = 10, boundary::outcome(Outcome::Expired);
    KESTRIKE_OUTCOME_CANCELLED = 11, boundary::outcome(Outcome::Cancelled);
    KESTRIKE_OUTCOME_STOPPED = 12, boundary::outcome(Outcome::Stopped);
    KESTRIKE_OUTCOME_CONTAINED = 13, boundary::outcome(Outcome::Contained);
    KESTRIKE_CAUSE_BUSY = 1, boundary::cause(Refusal::Busy);
    KESTRIKE_CAUSE_INVALID = 2, boundary::cause(Refusal::Invalid);
    KESTRIKE_CAUSE_STOPPED = 3, boundary::cause(Refusal::Stopped);
    KESTRIKE_CAUSE_CONTAINED = 4, boundary::cause(Refusal::Contained);
    KESTRIKE_TAKEN_PENDING = 1, boundary::TAKEN_PENDING;
    KESTRIKE_TAKEN_DONE = 2, boundary::TAKEN_DONE;
    KESTRIKE_TAKEN_GONE = 3, boundary::TAKEN_GONE;
    KESTRIKE_CANCEL_NOTHING = 1, boundary::cancelled(false);
    KESTRIKE_CANCEL_ENDED = 2, boundary::cancelled(true);
    KESTRIKE_OBJECT_KEY_LEN = 32, keyed(Handle::get);
    KESTRIKE_RELEASE_PORT_BACK = 1, boundary::release_stage(ReleaseStage::PortBack);
    KESTRIKE_RELEASE_CALLER_STOP = 2, boundary::release_stage(ReleaseStage::CallerStop);
    KESTRIKE_RELEASE_PORT_STOP = 3, boundary::release_stage(ReleaseStage::PortStop);
    KESTRIKE_RELEASE_RECEIVE_POOL = 4, boundary::release_stage(ReleaseStage::ReceivePool);
    KESTRIKE_RELEASE_HEADER_POOL = 5, boundary::release_stage(ReleaseStage::HeaderPool);
    KESTRIKE_RELEASE_PAYLOAD_POOL = 6, boundary::release_stage(ReleaseStage::PayloadPool);
    KESTRIKE_RELEASE_UNDO = 7, boundary::release_stage(ReleaseStage::Undo);
    KESTRIKE_RELEASE_PORT_CLOSE = 8, boundary::release_stage(ReleaseStage::PortClose);
    KESTRIKE_RELEASE_CALLER_DETACH = 9, boundary::release_stage(ReleaseStage::CallerDetach);
    KESTRIKE_RELEASE_ENVIRONMENT_FINISH = 10,
        boundary::release_stage(ReleaseStage::EnvironmentFinish);
    KESTRIKE_RELEASE_VIEW_DROP = 11, boundary::release_stage(ReleaseStage::ViewDrop);
    KESTRIKE_RELEASE_ARENA_RELEASE = 12, boundary::release_stage(ReleaseStage::ArenaRelease);
    KESTRIKE_POOL_READ_RESPONSE = 1, boundary::pool_kind(PoolKind::ReadResponse);
    KESTRIKE_POOL_RECEIVE_WRITE = 2, boundary::pool_kind(PoolKind::ReceiveWrite);
    KESTRIKE_POOL_MAINTENANCE = 3, boundary::pool_kind(PoolKind::Maintenance);
    KESTRIKE_POOL_PACKET_RECEIVE = 4, boundary::pool_kind(PoolKind::PacketReceive);
    KESTRIKE_POOL_PACKET_HEADER = 5, boundary::pool_kind(PoolKind::PacketHeader);
    KESTRIKE_POOL_RESERVATION = 6, boundary::pool_kind(PoolKind::Reservation);
    KESTRIKE_POOL_RECEIVE_SMALL = 7, boundary::pool_kind(PoolKind::ReceiveSmall);
    KESTRIKE_PAGE_2M = 1, boundary::page(HugepageSize::TwoMiB);
    KESTRIKE_PAGE_1G = 2, boundary::page(HugepageSize::OneGiB);
    KESTRIKE_NO_IOMMU_REFUSED = 1, boundary::no_iommu(false);
    KESTRIKE_NO_IOMMU_ALLOWED = 2, boundary::no_iommu(true);
    KESTRIKE_KEY_FUNCTION_KEY_NUMBER = 1, boundary::key_function(KeyFunction::KeyNumber);
    KESTRIKE_SUPERVISOR_PARKING = 1, boundary::supervisor(&Supervision::Parking);
    KESTRIKE_SUPERVISOR_CONTROLLER = 2, controller();
    KESTRIKE_LIST_CAP = 65535, boundary::LIST_CAP;
    KESTRIKE_PATH_CAP = 4096, boundary::PATH_CAP;
    KESTRIKE_KEY_LEN = 32, size_of::<PrincipalKey>();
    KESTRIKE_FETCH_RETRY_US_MIN = 1000, FetchConfig::MIN_RETRY_US;
    KESTRIKE_FETCH_RETRY_US_DEFAULT = 3000, FetchConfig::DEFAULT_RETRY_US;
    KESTRIKE_FETCH_ATTEMPTS_MIN = 3, FetchConfig::MIN_ATTEMPTS;
    KESTRIKE_FETCH_ATTEMPTS_DEFAULT = 30, FetchConfig::DEFAULT_ATTEMPTS;
    KESTRIKE_PEER_UNADMITTED = 1, boundary::admitted(false);
    KESTRIKE_PEER_ADMITTED = 2, boundary::admitted(true);
    KESTRIKE_SESSION_IDLE = 1, boundary::session_state(SessionState::Idle);
    KESTRIKE_SESSION_OPENING = 2, boundary::session_state(SessionState::Opening);
    KESTRIKE_SESSION_ACTIVE = 3, boundary::session_state(SessionState::Active);
    KESTRIKE_SESSION_FAILED = 4, boundary::session_state(SessionState::Failed);
    KESTRIKE_REKEY_DONE = 1, boundary::rekeyed(&Rekeyed::Done { decision: 0 });
    KESTRIKE_REKEY_REFUSED = 2, boundary::rekeyed(&Rekeyed::Refused {
        cause: Refusal::Busy,
        live: None,
        decision: None,
    });
    KESTRIKE_REKEY_SAME_EPOCH = 3, boundary::rekeyed(&Rekeyed::SameEpoch { decision: 0 });
    KESTRIKE_REKEY_DRAW = 4, boundary::rekeyed(&Rekeyed::Draw {
        error: EntropyError::Zero,
        decision: 0,
    });
    KESTRIKE_REKEY_EXPIRED = 5, boundary::rekeyed(&Rekeyed::Expired);
    KESTRIKE_REKEY_UNKNOWN = 6, boundary::rekeyed(&Rekeyed::Unknown { decision: 0 });
};

/// The name of the table's one number, the interface's generation: the
/// header's constant, the second head word its initializer writes and the
/// version call's answer.
const GENERATION: &str = "KESTRIKE_ABI_VERSION";

/// The two readings of the generation a compiler's probe prints behind the
/// values, each under its own expression: the second head word the header's
/// initializer writes, and the version call's answer.
const READINGS: [&str; 2] = ["config.version", "kestrike_version()"];

/// The rows no Rust item reads. None stands at this revision: every number
/// the header defines has its Rust reading, the containment's outcome and
/// its cause among them. A row joins or leaves this list in the change
/// that writes it.
const LITERAL: [&str; 0] = [];

/// Names every outcome and every cause with no catch-all arm, so the
/// enumerator a later change adds stops the build here until the match
/// names it. The match forces no reading: that change gives the row of
/// [`VALUES`] its Rust reading and takes it out of [`LITERAL`].
const fn every_member_has_its_reading(outcome: Outcome, cause: Refusal) {
    use Outcome as O;
    match outcome {
        O::Complete | O::Missing | O::Published | O::Acknowledged | O::NotStarted | O::Failed => {}
        O::Pressure | O::Unknown | O::OwnerUnavailable | O::Expired | O::Cancelled => {}
        O::Stopped | O::Contained => {}
    }
    match cause {
        Refusal::Busy | Refusal::Invalid | Refusal::Stopped | Refusal::Contained => {}
    }
}

/// The table's rows of the calls: for each name of [`EXPORTS`], in its
/// order, the result's type, the name and each parameter's type in order,
/// as the header spells them.
const CALLS: [&str; 18] = [
    "int32_t kestrike_cancel(kestrike_handle_token, kestrike_ticket, uint32_t *)",
    "int32_t kestrike_completion_release(kestrike_handle_token, kestrike_ticket)",
    "int32_t kestrike_counters(kestrike_handle_token, uint32_t, kestrike_counters_record *)",
    "int32_t kestrike_counters_peers(kestrike_handle_token, uint32_t, kestrike_peer_row *, uint32_t, uint32_t *)",
    "int32_t kestrike_get(kestrike_handle_token, const uint8_t *, uint64_t, uint64_t, kestrike_submit_result *)",
    "int32_t kestrike_handle(kestrike_runtime_token, kestrike_handle_token *)",
    "int32_t kestrike_invalidate(kestrike_handle_token, const uint8_t *, uint64_t, uint64_t, uint64_t, uint64_t, kestrike_submit_result *)",
    "int32_t kestrike_lend(kestrike_handle_token, kestrike_lend_result *)",
    "int32_t kestrike_lent_put(kestrike_handle_token, kestrike_loan_token, const kestrike_put *, kestrike_submit_result *)",
    "int32_t kestrike_lent_release(kestrike_handle_token, kestrike_loan_token)",
    "int32_t kestrike_lent_write(kestrike_handle_token, kestrike_loan_token, const uint8_t *, uint32_t, uint64_t *)",
    "int32_t kestrike_now_us(kestrike_handle_token, uint64_t *)",
    "int32_t kestrike_rekey(kestrike_handle_token, uint32_t, const uint8_t *, uint64_t, kestrike_rekey_result *)",
    "int32_t kestrike_start(const kestrike_config *, kestrike_start_result *)",
    "int32_t kestrike_stop(kestrike_runtime_token, kestrike_stop_report *)",
    "int32_t kestrike_take(kestrike_handle_token, kestrike_ticket, kestrike_taken *)",
    "uint32_t kestrike_version(void)",
    "int32_t kestrike_wait(kestrike_handle_token, kestrike_ticket, kestrike_taken *)",
];

/// A type of the interface with the header's spelling: what an exported
/// item takes or returns, and what a member of a record holds.
trait Spelled {
    fn spelled() -> String;
}

/// Spells each Rust type as the header's type of the same layout, and
/// lists each type's Rust name, as the list writes it, beside the header's.
macro_rules! spelled {
    ($($rust:ty => $header:literal,)*) => {
        $(
            impl Spelled for $rust {
                fn spelled() -> String {
                    $header.to_owned()
                }
            }
        )*

        const SPELLINGS: &[(&str, &str)] = &[$((stringify!($rust), $header)),*];
    };
}

spelled! {
    u8 => "uint8_t",
    u16 => "uint16_t",
    u32 => "uint32_t",
    i32 => "int32_t",
    u64 => "uint64_t",
    boundary::Config => "kestrike_config",
    boundary::RuntimeToken => "kestrike_runtime_token",
    boundary::HandleToken => "kestrike_handle_token",
    boundary::StartResult => "kestrike_start_result",
    boundary::StopReport => "kestrike_stop_report",
    boundary::CountersRecord => "kestrike_counters_record",
    boundary::Ticket => "kestrike_ticket",
    boundary::LoanToken => "kestrike_loan_token",
    boundary::SubmitResult => "kestrike_submit_result",
    boundary::LendResult => "kestrike_lend_result",
    boundary::Put => "kestrike_put",
    boundary::Taken => "kestrike_taken",
    boundary::Pool => "kestrike_pool",
    boundary::Peer => "kestrike_peer",
    boundary::PeerRow => "kestrike_peer_row",
    boundary::Client => "kestrike_client",
    boundary::Slot => "kestrike_slot",
    boundary::Completion => "kestrike_completion",
    boundary::RekeyResult => "kestrike_rekey_result",
}

impl<Element: Spelled, const COUNT: usize> Spelled for [Element; COUNT] {
    fn spelled() -> String {
        format!("{}[{COUNT}]", Element::spelled())
    }
}

impl<Pointee: Spelled> Spelled for *const Pointee {
    fn spelled() -> String {
        format!("const {} *", Pointee::spelled())
    }
}

impl<Pointee: Spelled> Spelled for *mut Pointee {
    fn spelled() -> String {
        format!("{} *", Pointee::spelled())
    }
}

/// The row of a call named `name` that answers `Answer` and takes
/// `parameters`, in the form of [`CALLS`].
fn call<Answer: Spelled>(name: &str, parameters: &[String]) -> String {
    let list = match parameters {
        [] => "void".to_owned(),
        parameters => parameters.join(", "),
    };
    format!("{} {name}({list})", Answer::spelled())
}

/// The type of an exported item, which gives the item's row by its own
/// result and parameters.
trait Item {
    fn row(&self, name: &str) -> String;
}

/// Gives a row to the exported items of each count of parameters named.
macro_rules! items {
    ($(($($parameter:ident)*))*) => {$(
        impl<Answer: Spelled, $($parameter: Spelled),*> Item
            for unsafe extern "C" fn($($parameter),*) -> Answer
        {
            fn row(&self, name: &str) -> String {
                call::<Answer>(name, &[$($parameter::spelled()),*])
            }
        }
    )*};
}

items! { () (A B) (A B C) (A B C D) (A B C D E) (A B C D E F G) }

/// The architecture of the committed rows, as a condition names it and as
/// `std::env::consts::ARCH` names the build's own. The cache crate's file
/// of rows stands under it, and the case of the stored release-only
/// exchange builds where the build's architecture is this one.
const ROWS: &str = "aarch64";

/// The lines of the cache crate's file of rows ([`LAYOUT`]) between its
/// one condition, which [`asserting`] writes from [`ROWS`], and its block,
/// as they should stand: its imports, the function that reads a member's
/// width and
/// the macro the block calls, each assertion of it with the numbers it
/// holds. This copy is what holds those lines: a macro that asserts less
/// is another text.
const ASSERTING: &str = r#"
use std::mem::offset_of;

use super::abi;

const fn width<Record, Member>(_: fn(&Record) -> &Member) -> usize {
    size_of::<Member>()
}

macro_rules! committed {
    ($(
        struct $name:ident size $size:literal alignment $alignment:literal for $record:path;
        $(field $of:ident $member:ident offset $offset:literal width $width:literal;)*
    )*) => {$(
        const _: () = {
            assert!(
                size_of::<$record>() == $size && align_of::<$record>() == $alignment,
                concat!("struct ", stringify!($name), " size ", $size, " alignment ", $alignment)
            );
            $(assert!(
                offset_of!($record, $member) == $offset
                    && width(|record: &$record| &record.$member) == $width,
                concat!(
                    "field ", stringify!($of), " ", stringify!($member),
                    " offset ", $offset, " width ", $width
                )
            );)*
        };
    )*};
}
"#;

/// The cache crate's file of rows behind its text, as it should stand:
/// [`ASSERTING`] and the block, with one line for each line of `rows`, the
/// committed rows' text: a member's row up to its type, and a struct's row
/// with its record's name in the boundary's module `abi` behind it, the
/// name [`SPELLINGS`] holds for the struct.
fn asserting(rows: &str) -> String {
    let row = |line: &str| {
        let row = line.split_once(" type ").map_or(line, |(row, _)| row);
        let record = row.strip_prefix("struct ");
        let Some(record) = record.and_then(|sized| sized.split(' ').next()) else {
            return format!("    {row};\n");
        };
        let held = SPELLINGS.iter().find(|(_, header)| *header == record);
        let (rust, _) = held.unwrap_or_else(|| panic!("`{record}` is no type of the list"));
        let rust = rust.strip_prefix("boundary::");
        let rust = rust.unwrap_or_else(|| panic!("`{record}` is no record of the boundary"));
        format!("    {row} for abi::{rust};\n")
    };
    let rows: String = rows.lines().map(row).collect();
    format!("\n#![cfg(target_arch = \"{ROWS}\")]\n{ASSERTING}\ncommitted! {{\n{rows}}}\n")
}

/// `source`, a module's text, behind its module text: from the first line
/// that opens with no `//!`.
fn behind(source: &str) -> &str {
    let text = source.lines().take_while(|line| line.starts_with("//!"));
    let text: usize = text.map(|line| line.len() + 1).sum();
    &source[text.min(source.len())..]
}

/// Whether `root`, the text of the boundary's root, names the module of the
/// rows under no attribute: one line that is `mod layout;` and no more,
/// with no attribute of its item ahead of it. An item's attributes stand
/// between the item ahead and its own line, across comments, empty lines
/// and lines that break, so the last line ahead that is neither empty nor
/// a line comment is the end of the item ahead: it opens no attribute and
/// closes, ahead of a comment of its own, with `;` or `}`.
fn unconditional(root: &str) -> bool {
    let lines: Vec<&str> = root.lines().collect();
    let named = |at: &usize| lines[*at] == "mod layout;";
    let named: Vec<usize> = (0..lines.len()).filter(named).collect();
    let [at] = named[..] else {
        return false;
    };
    let mut ahead = lines[..at].iter().rev().map(|line| line.trim());
    let ahead = ahead.find(|line| !line.is_empty() && !line.starts_with("//"));
    ahead.is_none_or(|line| {
        let code = line.split("//").next().unwrap_or_default().trim_end();
        !code.starts_with('#') && code.ends_with([';', '}'])
    })
}

/// The file of the cache crate that holds the boundary's records, below the
/// workspace's directory of crates.
const RECORDS: &str = "kestrike/src/native/hosted/boundary/abi.rs";

/// The file of the cache crate that holds the committed rows as constant
/// items, beside [`RECORDS`].
const LAYOUT: &str = "kestrike/src/native/hosted/boundary/layout.rs";

/// The boundary's root in the cache crate, which names the module of
/// [`LAYOUT`].
const BOUNDARY: &str = "kestrike/src/native/hosted/boundary.rs";

/// Makes `to` a copy of the directory `from` for a build that changes
/// `file`, a path below `from`: a link for each entry but the one on the way
/// to `file`, which is made as a directory in the same way, and `file`
/// itself, which is copied.
fn mirrored(from: &Path, to: &Path, file: &Path) {
    fs::create_dir(to).expect("the copy's directory is made");
    let mut rest = file.components();
    let head = rest.next().expect("a path below the directory");
    for entry in fs::read_dir(from).expect("the directory is listed") {
        let entry = entry.expect("an entry of the directory");
        let (name, path) = (entry.file_name(), entry.path());
        let copy = to.join(&name);
        match (name == head.as_os_str(), rest.as_path()) {
            (false, _) => symlink(&path, &copy).expect("an entry is linked"),
            (true, rest) if rest.as_os_str().is_empty() => {
                fs::copy(&path, &copy).expect("the file is copied");
            }
            (true, rest) => mirrored(&path, &copy, rest),
        }
    }
}

/// `git`, to be started in `directory` with the search path as its whole
/// environment and with its search for a repository ended at `ceiling`. A
/// caller's own `GIT_DIR` and `GIT_WORK_TREE`, as a hook's, so select no
/// other tree for it: under them `git apply` in a copy below the caller's
/// checkout takes the copy for a directory of that checkout, changes no
/// file and ends with 0.
fn git(directory: &Path, ceiling: &Path) -> Command {
    let mut git = Command::new("git");
    git.env_clear().current_dir(directory);
    git.env("PATH", std::env::var_os("PATH").unwrap_or_default());
    git.env("GIT_CEILING_DIRECTORIES", ceiling);
    git
}

/// The Cargo command `act` of the release profile for the crate alone, on
/// a private copy of what the build needs, made in `own`; `build` is the
/// command that builds the library that ships. The copy is the
/// workspace's manifest and lock, a link for each crate, and the cache
/// crate mirrored down to [`RECORDS`], a copy that `plant`, a stored patch,
/// changes where one is named. The command's target directory stands in
/// `own` as well. The command states the compiler's flags itself, in the
/// variable that Cargo reads ahead of each other source of them: the
/// feature that the workspace's configuration gives a build for the rows'
/// architecture, and the debug assertions as `asserted`, which stand last
/// on a compiler's line and so decide. A flag of a caller's environment or
/// of a configuration file so reaches the command in no way, and its
/// error stream holds no mark of a color. The command names no manifest:
/// it is returned with the copy's manifest of the crate, which
/// [`shipped::built`] names to a build.
fn private(own: &Path, plant: Option<&str>, act: &str, asserted: bool) -> (Command, PathBuf) {
    let top = fs::canonicalize(shipped::crate_dir().join("../..")).expect("the checkout's top");
    let (tree, target) = (own.join("tree"), own.join("target"));
    fs::create_dir_all(&tree).expect("the copy's directory is made");
    for file in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(top.join(file), tree.join(file)).expect("the manifest and the lock are copied");
    }
    let (crates, records) = (top.join("crates"), Path::new(RECORDS));
    mirrored(&crates, &tree.join("crates"), records);
    if let Some(plant) = plant {
        let plant = shipped::crate_dir().join("tests/abi/plants").join(plant);
        shipped::output(git(&tree, own).arg("apply").arg(plant));
    }
    let manifest = tree.join("crates/kestrike-c/Cargo.toml");
    let mut cargo = Command::new(env!("CARGO"));
    cargo.args([act, "--locked", "--release", "-p", "kestrike-c"]);
    cargo.env("CARGO_TARGET_DIR", &target);
    cargo.env("CARGO_BUILD_BUILD_DIR", &target);
    let asserted = format!("debug-assertions={asserted}");
    let flags = ["-C", "target-feature=+lse", "-C", &asserted];
    cargo.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\u{1f}"));
    cargo.env("CARGO_TERM_COLOR", "never");
    cargo.current_dir(shipped::crate_dir());
    (cargo, manifest)
}

/// Whether `cargo` ran to a status of 0, and its error stream where not.
fn passed(cargo: &mut Command) -> Result<(), String> {
    let run = cargo.output().expect("Cargo starts");
    match run.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&run.stderr).into_owned()),
    }
}

/// The row of each exported item of the crate's root, by the item's own
/// types, in the order of [`EXPORTS`]. An item is named with a place for
/// each parameter and none of its types, and read as a pointer to an
/// `unsafe` function, which an item that is not `unsafe` is as well.
fn items() -> Vec<String> {
    macro_rules! item {
        ($name:ident($($place:tt)*)) => {{
            let item: unsafe extern "C" fn($($place),*) -> _ = root::$name;
            item.row(stringify!($name))
        }};
    }
    vec![
        item!(kestrike_cancel(_ _ _)),
        item!(kestrike_completion_release(_ _)),
        item!(kestrike_counters(_ _ _)),
        item!(kestrike_counters_peers(_ _ _ _ _)),
        item!(kestrike_get(_ _ _ _ _)),
        item!(kestrike_handle(_ _)),
        item!(kestrike_invalidate(_ _ _ _ _ _ _)),
        item!(kestrike_lend(_ _)),
        item!(kestrike_lent_put(_ _ _ _)),
        item!(kestrike_lent_release(_ _)),
        item!(kestrike_lent_write(_ _ _ _ _)),
        item!(kestrike_now_us(_ _)),
        item!(kestrike_rekey(_ _ _ _ _)),
        item!(kestrike_start(_ _)),
        item!(kestrike_stop(_ _)),
        item!(kestrike_take(_ _ _)),
        item!(kestrike_version()),
        item!(kestrike_wait(_ _ _)),
    ]
}

/// The text of the table's probe for `values` and `calls`, valid as C11 and
/// as C++17: a program that includes the header and prints `<name>
/// <number>` for each value as its compiler reads the name, and then each
/// of [`READINGS`] under its own expression. For each call it holds a
/// pointer of the row's type to the name the header declares, which a
/// compiler refuses where the header declares the call with another type.
fn table<Call: AsRef<str>>(values: &[Value], calls: &[Call]) -> String {
    let mut text = String::from("#include <kestrike.h>\n#include <stdio.h>\n\nint main(void)\n{\n");
    text.push_str("\tkestrike_config config = KESTRIKE_CONFIG_INIT;\n");
    for name in values.iter().map(|(name, ..)| *name).chain(READINGS) {
        text.push_str(&format!(
            "\tprintf(\"{name} %lld\\n\", (long long)({name}));\n"
        ));
    }
    for row in calls {
        let (result, rest) = row.as_ref().split_once(' ').unwrap_or_default();
        let (name, list) = rest.split_once('(').unwrap_or_default();
        text.push_str(&format!(
            "\t{{ {result} (*call)({list} = &{name}; (void)call; }}\n"
        ));
    }
    text.push_str("\treturn 0;\n}\n");
    text
}

/// Writes `text`, a probe's source, into a directory of this call's own and
/// gives `read` its path.
fn written<Read>(text: &str, read: impl FnOnce(&Path) -> Read) -> Read {
    let own = shipped::own_dir("abi");
    let source = own.join("probe.c");
    fs::write(&source, text).expect("the probe is written");
    let read = read(&source);
    fs::remove_dir_all(&own).expect("the probe's directory is removed");
    read
}

/// What `compiler` reads of the table: the lines the probe of `text` prints,
/// built under `language`'s words and [`STRICT`] and linked against the
/// shipped library, in the place where its build left it. The helper holds
/// the probe to that file ahead of its run, by the name it needs and by
/// the file its loader maps.
fn compiler_reads(compiler: &str, language: &[&str], text: &str) -> String {
    written(text, |source| {
        let mut compile = Command::new(compiler);
        compile.args(language).args(STRICT).arg("-I").arg(include());
        let link = ["-lkestrike_c"];
        shipped::program(
            shipped::library(),
            "abi",
            "table",
            compile.arg(source),
            &link,
        )
    })
}

/// Holds `printed`, what a probe of the table printed, to `values`: each
/// line is its row's name and number as the probe prints them, and the
/// lines are the rows in order, with each of [`READINGS`] at the
/// generation's number behind them. Names each line that is another than
/// its row's, and the first row that has no line.
fn read_alike(printed: &str, values: &[Value]) -> Result<(), String> {
    let generation = values.iter().find(|(name, ..)| *name == GENERATION);
    let readings = generation.map(|(_, number, _)| READINGS.map(|name| (name, *number)));
    let rows = values.iter().map(|(name, number, _)| (*name, *number));
    let mut rows = rows.chain(readings.into_iter().flatten());
    let mut others = Vec::new();
    for line in printed.lines() {
        let row = rows.next();
        let own = row.map(|(name, number)| format!("{name} {number}"));
        if own.as_deref() != Some(line) {
            others.push(format!("`{line}` where the table holds {row:?}"));
        }
    }
    others.extend(rows.next().map(|(name, _)| format!("no line `{name}`")));
    match others.is_empty() {
        true => Ok(()),
        false => Err(format!("the probe printed {}", others.join(", "))),
    }
}

/// Holds each Rust reading of `values` to its row's number, and names each
/// row whose reading is another.
fn rust_reads(values: &[Value]) -> Result<(), String> {
    let read = |(name, number, rust): &Value| rust.map(|rust| (*name, rust(), *number));
    let other = |(name, read, number): (&str, i128, i128)| {
        (read != number).then(|| format!("{name} as {read} where the table holds {number}"))
    };
    let others: Vec<String> = values.iter().filter_map(read).filter_map(other).collect();
    match others.is_empty() {
        true => Ok(()),
        false => Err(format!("Rust reads {}", others.join(", "))),
    }
}

/// The names `header` defines as numbers, in its order, read through the
/// one closed form of a definition: `#define`, a name and a decimal number.
/// It passes the header's guard and its initializer, which define no
/// number, its include of `<stdint.h>` and the two conditions it opens and
/// closes; it names the first directive of another form.
fn stated(header: &str) -> Result<Vec<String>, String> {
    let code = uncommented(header)?;
    let directives = code
        .lines()
        .filter(|line| line.trim_start().starts_with('#'));
    let mut names = Vec::new();
    for line in directives {
        let words: Vec<&str> = line.split_whitespace().collect();
        let constant = |name: &str| {
            let letter =
                |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_';
            name.starts_with("KESTRIKE_") && name.bytes().all(letter)
        };
        match words[..] {
            ["#define", name, value] if constant(name) && number(value).is_some() => {
                names.push(name.to_owned());
            }
            ["#define", "KESTRIKE_H"] | ["#define", "KESTRIKE_CONFIG_INIT", "\\"] => {}
            ["#include", "<stdint.h>"] | ["#ifndef", "KESTRIKE_H"] => {}
            ["#ifdef", "__cplusplus"] | ["#endif"] => {}
            _ => return Err(format!("a directive of another form: `{line}`")),
        }
    }
    Ok(names)
}

/// The two pins, the cases that stand with them and their controls, in a
/// module of their own, so the test inventory names them as cases the
/// target must hold.
mod pins {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{
        BOUNDARY, EXPORTS, LANGUAGES, LAYOUT, ROWS, Row, STRICT, alike, asserting, behind,
        compiled, declared, defined, digest, exported, git, header, include, kept, object, passed,
        printed, private, probe, reading, rows, rust, shipped, table, uncommented, unconditional,
        written,
    };

    /// The stored plants, each beside the case of this target that reads it
    /// red: a patch under `tests/abi/plants`, which `git apply` takes from
    /// the checkout's top.
    const PLANTS: [(&str, fn()); 3] = [
        (
            "a-member-widened-in-the-header.patch",
            every_struct_of_the_header_has_one_layout_in_rust_c_cpp_and_the_committed_rows,
        ),
        (
            "two-members-exchanged-in-the-header.patch",
            every_struct_of_the_header_has_one_layout_in_rust_c_cpp_and_the_committed_rows,
        ),
        (
            "one-export-more.patch",
            the_shipped_library_defines_the_committed_names_and_no_other,
        ),
    ];

    /// One more stored patch, of the cache crate, which no reader applies to
    /// the checkout: under it the counters' members `busy` and
    /// `late_results` change places in a build without debug assertions
    /// alone, so this target's own build lays the record out as committed.
    /// Its case applies it to private copies of what the release build
    /// needs.
    const EXCHANGED: &str = "two-members-exchanged-in-the-release-build-alone.patch";

    /// The committed rows' text, read from the checkout under test.
    fn stored() -> String {
        let table = shipped::crate_dir().join("tests/abi/layout.aarch64");
        fs::read_to_string(table).expect("the committed rows")
    }

    /// The committed rows, which are of
    /// the closed form, and the structs they lay out, each member under its
    /// committed type.
    fn committed() -> (Vec<Row>, super::Structs) {
        rows(&stored()).expect("the committed rows are of the one closed form")
    }

    /// The text of `file`, a file of the cache crate below the workspace's
    /// directory of crates, in the checkout under test.
    fn cached(file: &str) -> String {
        let file = shipped::crate_dir().join("..").join(file);
        fs::read_to_string(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()))
    }

    /// The layout pin. The shipped library builds: on AArch64 its build
    /// evaluates the committed rows against the records as that build lays
    /// them out, so a run of this case alone does not pass where a record
    /// of the release build is another than its rows. Each compiler's probe
    /// prints its reading of the
    /// header through the rows' closed form, and both readings equal the
    /// rows Rust gives for the boundary's records: every struct's size and
    /// alignment and every member's offset and width. On aarch64 the
    /// committed rows equal them too.
    #[test]
    fn every_struct_of_the_header_has_one_layout_in_rust_c_cpp_and_the_committed_rows() {
        shipped::library();
        let (rust, _) = rust();
        for (compiler, language) in LANGUAGES {
            let printed = printed(compiler, &language, &[], &probe(), &[]);
            let read = rows(&printed);
            let (read, _) =
                read.unwrap_or_else(|other| panic!("{compiler}'s probe printed {other}"));
            assert_eq!(alike(compiler, &read, &rust), Ok(()));
        }
        if cfg!(target_arch = "aarch64") {
            assert_eq!(alike("the committed table", &committed().0, &rust), Ok(()));
        }
    }

    /// The coverage of the layout pin. The header's text, read through the
    /// one closed form of a struct and of a member, declares the structs
    /// and the members the committed rows lay out, in order and each under
    /// the type its committed row holds: every struct and every member has
    /// its row, and a member's type moves no less than its place does.
    /// Each member's type, as the header spells it, is also the type of the
    /// Rust record's member of that name. The case prints both counts.
    #[test]
    fn the_committed_rows_hold_every_struct_and_member_of_the_header_s_text() {
        let declared = declared(&header()).expect("the header's structs are of the closed form");
        let (_, pinned) = committed();
        let members = |structs: &super::Structs| -> usize {
            structs.iter().map(|(_, members)| members.len()).sum()
        };
        println!(
            "the header declares {} structs and {} members; the committed rows lay out {} and {}",
            declared.len(),
            members(&declared),
            pinned.len(),
            members(&pinned)
        );
        assert_eq!(declared, pinned, "the committed rows, member by member");
        assert_eq!(
            declared,
            rust().1,
            "the records Rust lays out, member by member"
        );
    }

    /// A member retyped at an equal width reads red in the coverage case,
    /// though no row's numbers move: another signedness, another pointee
    /// and an array of other elements, each under the member's own name,
    /// give it another type than the Rust member's, and another than its
    /// committed row's, which a Rust record retyped alike leaves red.
    #[test]
    fn control_a_member_retyped_at_an_equal_width_reads_red() {
        let (header, (_, typed), (_, pinned)) = (header(), rust(), committed());
        for (stated, retyped) in [
            ("\tuint32_t count;\n", "\tint32_t count;\n"),
            ("\tconst uint8_t *key;\n", "\tconst uint32_t *key;\n"),
            ("\tuint8_t address[4];\n", "\tuint16_t address[2];\n"),
        ] {
            assert!(header.contains(stated), "the header declares `{stated}`");
            let planted = declared(&header.replacen(stated, retyped, 1));
            let planted = planted.expect("a member retyped at an equal width");
            assert_ne!(planted, typed, "{retyped}");
            assert_ne!(planted, pinned, "{retyped}: the committed type");
        }
    }

    /// The symbol pin. The defined dynamic symbols of the shipped library,
    /// read through the one closed form of a line of `nm`, are the
    /// committed names, in both directions, each under the prefix. The case
    /// prints the SHA-256 of the object it read.
    #[test]
    fn the_shipped_library_defines_the_committed_names_and_no_other() {
        let [_, symbols, ..] = object();
        let names = defined(symbols).unwrap_or_else(|other| panic!("nm printed {other}"));
        assert_eq!(exported(&names, &EXPORTS), Ok(()));
    }

    /// The dynamic section of the object whose symbols the pin read holds
    /// the flag that keeps the library loaded, under the same digest, which
    /// the case prints. A C host that loads that one copy and closes its
    /// handle finds the object still mapped, and its second load gives the
    /// first one's handle and address.
    #[test]
    fn the_shipped_library_holds_the_flag_and_stays_mapped_behind_a_close() {
        let [_, _, flags, hosted] = object();
        assert!(kept(flags), "no NODELETE on a (FLAGS_1) line of: {flags}");
        assert_eq!(hosted, "closed 0\nmapped 1\nsame 1\n");
    }

    /// Each stored plant applies to the checkout under test or stands
    /// applied in it, so a reader can plant it. [`EXCHANGED`], which its
    /// case applies to a copy of the checkout's file, applies to the
    /// checkout forward: a checkout in which it stands applied gives that
    /// case a file the patch no longer applies to. The plants' directory
    /// holds the table's patches, that one and no other file.
    #[test]
    fn each_stored_plant_applies_to_the_checkout_and_has_its_row() {
        let plants = shipped::crate_dir().join("tests/abi/plants");
        let top = fs::canonicalize(shipped::crate_dir().join("../..")).expect("the checkout's top");
        let above = top.parent().expect("a directory above the checkout");
        let patches = PLANTS.iter().map(|(patch, _)| *patch).chain([EXCHANGED]);
        for patch in patches.clone() {
            let applies = |reversed: Option<&str>| {
                let mut apply = git(&top, above);
                apply
                    .args(["apply", "--check"])
                    .args(reversed)
                    .arg(plants.join(patch));
                apply.output().expect("git starts").status.success()
            };
            let planted = patch != EXCHANGED && applies(Some("-R"));
            assert!(applies(None) || planted, "{patch} does not apply");
        }
        let stored = fs::read_dir(&plants).expect("the plants' directory");
        let name = |entry: std::io::Result<fs::DirEntry>| entry.expect("an entry").file_name();
        let mut stored: Vec<_> = stored.map(name).collect();
        stored.sort();
        let mut named: Vec<_> = patches.map(std::ffi::OsString::from).collect();
        named.sort();
        assert_eq!(stored, named);
    }

    /// The layout comparison fails on rows with one member's width changed,
    /// on rows with two members' offsets exchanged and on rows one short.
    #[test]
    fn control_the_layout_comparison_fails_on_a_changed_width_and_on_exchanged_offsets() {
        let (rust, _) = rust();
        let at = |record: &str, member: &str| {
            let row = |row: &Row| row.0 == record && row.1.as_deref() == Some(member);
            rust.iter().position(row).expect("the member's row")
        };
        assert_eq!(alike("the table", &rust, &rust), Ok(()));
        let mut widened = rust.clone();
        widened[at("kestrike_put", "ttl_ms")].3 = 8;
        let refused = alike("the planted table", &widened, &rust).expect_err("a changed width");
        assert!(refused.contains("ttl_ms"), "{refused}");
        let first = at("kestrike_stop_report", "outcome_present");
        let second = at("kestrike_stop_report", "held_present");
        let mut exchanged = rust.clone();
        (exchanged[first].2, exchanged[second].2) = (rust[second].2, rust[first].2);
        let refused = alike("the planted table", &exchanged, &rust).expect_err("two offsets");
        assert!(refused.contains("outcome_present"), "{refused}");
        let short = &rust[..rust.len() - 1];
        let refused = alike("the planted table", short, &rust).expect_err("a row short");
        assert!(refused.contains("reads None"), "{refused}");
    }

    /// The probe built with a packing of one byte around its include does
    /// not compile, in either language, for the assertion on a record of a
    /// place and its generation; the probe as it stands compiles.
    #[test]
    fn control_the_probe_under_a_packing_of_one_byte_does_not_compile() {
        let text = fs::read_to_string(probe()).expect("the probe");
        let include = "#include <kestrike.h>\n";
        assert!(text.contains(include), "the probe includes the header");
        let packed = format!("#pragma pack(push, 1)\n{include}#pragma pack(pop)\n");
        let packed = text.replacen(include, &packed, 1);
        for (compiler, language) in LANGUAGES {
            let taken = |text: &str| written(text, |source| compiled(compiler, &language, source));
            assert_eq!(taken(&text), Ok(()), "{compiler}");
            let refused = taken(&packed).expect_err("a probe under another packing");
            let asserted = "kestrike_ticket is laid out under another packing";
            assert!(refused.contains(asserted), "{compiler}: {refused}");
        }
    }

    /// The set comparison fails on a list with one added name, on a listing
    /// with one stray name of the native layer or of the threads' library,
    /// and on a listing that lost an export.
    #[test]
    fn control_the_set_comparison_fails_on_an_added_name_a_stray_name_and_a_lost_export() {
        let line = |name: &&str| format!("00000000000305e8 T {name}\n");
        let listing: String = EXPORTS.iter().map(line).collect();
        let names = defined(&listing).expect("a listing of the closed form");
        assert_eq!(exported(&names, &EXPORTS), Ok(()));
        let added = [&EXPORTS[..], &["kestrike_planted"]].concat();
        let refused = exported(&names, &added).expect_err("a list with one name more");
        assert!(
            refused.contains("lacks [\"kestrike_planted\"]"),
            "{refused}"
        );
        for stray in ["spdk_nvme_probe", "rte_eal_init", "pthread_create"] {
            let listing = format!("{listing}{}", line(&stray));
            let names = defined(&listing).expect("a listing of the closed form");
            let refused = exported(&names, &EXPORTS).expect_err(stray);
            let beside = format!("defines [\"{stray}\"] beside the list");
            let outside = format!("[\"{stray}\"] stand outside");
            assert!(
                refused.contains(&beside) && refused.contains(&outside),
                "{refused}"
            );
            let listed = [&EXPORTS[..], &[stray]].concat();
            let refused = exported(&names, &listed).expect_err("a listed name with no prefix");
            assert!(refused.contains("defines [] beside the list and lacks [] of it"));
        }
        let lost = listing.replacen(&line(&"kestrike_wait"), "", 1);
        let names = defined(&lost).expect("a listing of the closed form");
        let refused = exported(&names, &EXPORTS).expect_err("a lost export");
        assert!(refused.contains("lacks [\"kestrike_wait\"]"), "{refused}");
    }

    /// The flag's read is red on a listing whose `(FLAGS_1)` line holds
    /// other flags alone, and on an object linked without the flag, which a
    /// close of its handle unmaps; linked with the flag it reads green and
    /// stays mapped. Behind each reading's copy the path is linked the other
    /// way, and all four readings are still the first object's.
    #[test]
    fn control_the_flag_s_read_is_red_on_an_object_linked_without_it() {
        let flags = " 0x000000006ffffffb (FLAGS_1)            Flags: NOW";
        assert!(!kept(flags) && kept(&format!("{flags} NODELETE")));
        let path = " 0x1d (RUNPATH) Library runpath: [/a (FLAGS_1) NODELETE /b]";
        assert!(!kept(" 0x1e (FLAGS) NODELETE") && !kept(path));
        let own = shipped::own_dir("abi");
        let (source, object) = (own.join("planted.c"), own.join("libplanted.so"));
        let linked = |flagged: bool| {
            let text = format!("int kestrike_version(void) {{ return 1; }}\nint kept_{flagged};\n");
            fs::write(&source, text).expect("the planted object's source");
            let (compiler, language) = LANGUAGES[0];
            let mut link = Command::new(compiler);
            link.args(language).args(STRICT).args(["-shared", "-fPIC"]);
            link.args(flagged.then_some("-Wl,-z,nodelete"));
            shipped::output(link.arg(&source).arg("-o").arg(&object));
            digest::sha256(&object)
        };
        for (flagged, hosts) in [
            (false, "closed 0\nmapped 0\nsame 0\n"),
            (true, "closed 0\nmapped 1\nsame 1\n"),
        ] {
            let ahead = linked(flagged);
            let [copied, symbols, dynamic, hosted] = reading(&object, || drop(linked(!flagged)));
            assert_eq!(copied, ahead, "the copy is the object as it stood");
            assert_ne!(
                copied,
                digest::sha256(&object),
                "another object stands at the path"
            );
            assert!(symbols.contains(&format!(" B kept_{flagged}\n")));
            assert_eq!(kept(&dynamic), flagged, "{dynamic}");
            assert_eq!(hosted, hosts, "flagged: {flagged}");
        }
        fs::remove_dir_all(&own).expect("the planted object's directory is removed");
    }

    /// Each closed form refuses what stands outside it: a row and a line of
    /// `nm` of another form, a member or a struct of the header that is of
    /// another form, a statement outside the structs that is no prototype
    /// of one exported call, and a header with a line comment or with a
    /// directive in its other spelling, each planted inside a prototype;
    /// and a member the header gains has no committed row.
    #[test]
    fn control_each_closed_form_refuses_what_stands_outside_it() {
        let pool = "struct kestrike_pool size 12 alignment 4";
        let kind = "field kestrike_pool kind offset 0 width 4";
        let typed = vec![(
            "kestrike_pool".to_owned(),
            vec!["const uint8_t * kind".to_owned()],
        )];
        let read = rows(&format!("{pool}\n{kind} type const uint8_t *\n"));
        assert_eq!(
            read.map(|(rows, structs)| (rows.len(), structs)),
            Ok((2, typed))
        );
        for other in [
            "struct kestrike_pool size 12",
            "struct kestrike_pool 12 4",
            "struct kestrike_pool size 012 alignment 4",
            "struct kestrike_pool size 12 alignment 4 ",
            "union kestrike_pool size 12 alignment 4",
            kind,
            format!("{pool}\nfield kestrike_peer port offset 4 width 2").as_str(),
            format!("{pool}\n\n{kind}").as_str(),
            format!("{pool}\n{kind} type").as_str(),
            format!("{pool}\n{kind} type ").as_str(),
        ] {
            let refused = rows(other).expect_err(other);
            assert!(
                refused.starts_with("a line of another form"),
                "{other}: {refused}"
            );
        }
        for other in [
            "00000000000305e8 T",
            "305e8 T kestrike_get",
            "00000000000305e8 T kestrike_get more",
            "                 U malloc",
        ] {
            assert!(defined(other).is_err(), "{other}");
        }
        let header = header();
        let member = "\tuint32_t count;\n";
        assert!(header.contains(member), "the header declares `{member}`");
        for other in [
            "\tuint32_t count : 4;\n",
            "\tuint32_t count, spare;\n",
            "\tunsigned int count;\n",
            "\tstruct { uint32_t count; } inner;\n",
            "\tuint32_t (*count)(void);\n",
        ] {
            let refused = declared(&header.replacen(member, other, 1)).expect_err(other);
            assert!(refused.contains("of another form"), "{other}: {refused}");
        }
        for other in [
            "struct planted",
            "static const uint32_t KESTRIKE_PLANTED = 5",
            "typedef uint32_t kestrike_planted",
            "uint32_t kestrike_planted(void)",
            "uint32_t kestrike_version",
            "uint32_t kestrike_version(void), planted(void)",
        ] {
            let refused = format!("a statement of another form: `{other}`");
            assert_eq!(declared(&format!("{header}\n{other};\n")), Err(refused));
        }
        let more = header.replacen(member, &format!("{member}\tuint32_t spare;\n"), 1);
        let more = declared(&more).expect("a member of the closed form");
        assert_ne!(more, committed().1);
        assert_eq!(
            uncommented("typedef/**/struct").as_deref(),
            Ok("typedef struct")
        );
        let start = "int32_t kestrike_start(const kestrike_config *config,\n";
        assert!(header.contains(start), "the header declares the start");
        for line in ["// a line comment\n", "%:define KESTRIKE_EXTRA 5\n"] {
            let inside = declared(&header.replacen(start, &format!("{start}{line}"), 1));
            let refused = inside.expect_err("a line inside a prototype");
            assert!(refused.starts_with(&format!("a `{}` in the header", &line[..2])));
        }
    }

    /// What each build of the cache crate for AArch64 Linux asserts, the release
    /// build of the library among them, is the committed rows. Behind its
    /// text the crate's file of rows is, byte for byte, what this target
    /// renders: its own copy of the lines ahead of the block, the file's one
    /// condition among them, and the block from the committed rows' text.
    /// So no row stands without its line, and no line, condition or macro
    /// stands there that this target does not state. The boundary's root
    /// names the file's module in one line with no attribute ahead of it,
    /// so no attribute there leaves the file out of a build. Where the file
    /// differs,
    /// the case prints the text as it should stand.
    #[test]
    fn the_boundary_s_layout_holds_each_committed_row_and_stands_under_one_condition() {
        let rendered = asserting(&stored());
        assert!(
            behind(&cached(LAYOUT)) == rendered,
            "behind its text `crates/{LAYOUT}` should read:\n{rendered}"
        );
        assert!(
            unconditional(&cached(BOUNDARY)),
            "`crates/{BOUNDARY}` holds one line `mod layout;` with no attribute ahead of it"
        );
    }

    /// The comparison of the file of rows fails on a file with one number
    /// of a row changed, with one row left out, with a second condition
    /// laid on the file and with a macro that asserts no alignment; and on
    /// the file as it stands once a committed row changed a number. The
    /// reading of the boundary's root fails on a root that names the module
    /// under a condition, on the line ahead, on the same line, ahead of a
    /// comment, ahead of an empty line and in an attribute that breaks
    /// over lines, on one that names it with more on its line, and on one
    /// that does not name it.
    #[test]
    fn control_the_assertions_comparison_fails_on_a_changed_line_a_condition_and_a_lesser_macro() {
        let (source, rendered) = (cached(LAYOUT), asserting(&stored()));
        assert!(behind(&source) == rendered);
        let row = "    field kestrike_counters_record busy offset 8 width 8;\n";
        let file = "#![cfg(target_arch = \"aarch64\")]\n";
        let aligned = " && align_of::<$record>() == $alignment";
        for (stated, planted) in [
            (row, row.replacen("offset 8", "offset 16", 1)),
            (row, String::new()),
            (file, format!("{file}#![cfg(debug_assertions)]\n")),
            (aligned, String::new()),
        ] {
            assert!(source.contains(stated), "the file holds `{stated}`");
            let planted = source.replacen(stated, &planted, 1);
            assert!(behind(&planted) != rendered, "a file without `{stated}`");
        }
        let moved = stored().replacen("busy offset 8 ", "busy offset 16 ", 1);
        assert!(behind(&source) != asserting(&moved), "a moved row");
        let (root, named) = (cached(BOUNDARY), "\nmod layout;\n");
        assert!(unconditional(&root) && root.contains(named));
        for planted in [
            "\n#[cfg(debug_assertions)]\nmod layout;\n",
            "\n#[cfg(debug_assertions)] mod layout;\n",
            "\n#[cfg(debug_assertions)]\n// The rows.\nmod layout;\n",
            "\n#[cfg(debug_assertions)]\n\nmod layout;\n",
            "\n#[cfg(\n    debug_assertions\n)]\nmod layout;\n",
            "\n#[cfg(\n    debug_assertions\n)] // The rows;\nmod layout;\n",
            "\n",
        ] {
            let planted = root.replacen(named, planted, 1);
            assert!(!unconditional(&planted), "a root with `{planted}`");
        }
        let noted = root.replacen(named, "\n// The rows.\n\nmod layout;\n", 1);
        assert!(unconditional(&noted), "a comment is no attribute");
    }

    /// On AArch64 alone, the architecture of the committed rows: on another
    /// one the cache crate holds no row, and the case makes no build, asks
    /// nothing and prints one line that says so. Its condition is the one
    /// at the head of the cache crate's file of rows, which it reads on
    /// each architecture and holds to [`ROWS`]: the file's one condition is
    /// that architecture's and no other stands beside it, so neither the
    /// file's condition nor this case's changes alone. The case of
    /// [`EXCHANGED`]. The patch moves `busy` behind `late_results`, the
    /// member directly behind it, in a build without debug assertions, and
    /// changes nothing else; the two members' committed rows stand directly
    /// behind each other at one width, so the plant changes those two rows.
    /// The case holds the patch's text and the two rows to that on each
    /// architecture. The release build of a
    /// private copy of the crate under that patch stops, and its error
    /// stream names one failed assertion, found by the error's code
    /// wherever its line holds it: the row of `busy` up to its type, the
    /// first of the two, at which the record's block ends. The same build
    /// of a copy
    /// without the patch passes, by its own status, and a check of a copy
    /// under the patch with debug assertions on passes as well: the members
    /// change places in a build without them alone, and a patch that
    /// exchanges them in each build fails that check. The three commands
    /// state the compiler's flags themselves ([`private`]), so a caller's
    /// flags do not reach them; the two builds are otherwise the command
    /// that builds the library that ships. Each
    /// command writes below the case's own directory alone, which the case
    /// removes ahead of its assertions. The three run at once, so the host
    /// holds the memory of two release builds of the crate and of one check
    /// while the case runs, and of a third build where the helper's own
    /// build of the library runs in the same minutes.
    #[test]
    fn on_aarch64_the_release_build_stops_at_its_row_where_two_members_change_places_in_it_alone() {
        let (file, built) = (cached(LAYOUT), std::env::consts::ARCH);
        let conditions = file.lines().filter(|line| line.starts_with("#!["));
        assert_eq!(
            conditions.collect::<Vec<_>>(),
            [format!("#![cfg(target_arch = \"{ROWS}\")]")],
            "the condition of `crates/{LAYOUT}`, which is this case's own"
        );
        let plant = shipped::crate_dir()
            .join("tests/abi/plants")
            .join(EXCHANGED);
        let plant = fs::read_to_string(plant).expect("the stored patch");
        let hunk = plant.split_once("\n@@").map_or("", |(_, hunk)| hunk);
        let line = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
        let moved = "pub entries_in_use: u64,|+ #[cfg(debug_assertions)]|pub busy: u64,|pub late_results: u64,|+ #[cfg(not(debug_assertions))]|+ pub busy: u64,|pub fetch_get_retries: u64,";
        assert_eq!(
            hunk.lines().skip(1).map(line).collect::<Vec<_>>().join("|"),
            moved,
            "the patch moves `busy` behind `late_results` and nothing else"
        );
        let rows = "field kestrike_counters_record busy offset 8 width 8 type uint64_t\n\
                    field kestrike_counters_record late_results offset 16 width 8 type uint64_t\n";
        assert!(stored().contains(rows), "the two rows the plant changes");
        if built != ROWS {
            println!(
                "abi: this build is for {built} and the committed rows are for {ROWS}: the case made no build and asked nothing of the release build"
            );
            return;
        }
        let own = shipped::own_dir("abi");
        let copy =
            |name: &str, plant, act, asserted| private(&own.join(name), plant, act, asserted);
        let (plain, planted, asserted) = std::thread::scope(|acts| {
            let build = |name: &str, plant| {
                let (mut cargo, manifest) = copy(name, plant, "build", false);
                shipped::built(&mut cargo, &manifest, &own.join(name).join("target"))
            };
            let planted = acts.spawn(move || build("planted", Some(EXCHANGED)));
            let asserted = acts.spawn(|| {
                let (mut cargo, manifest) = copy("asserted", Some(EXCHANGED), "check", true);
                passed(cargo.arg("--manifest-path").arg(manifest))
            });
            let plain = build("plain", None);
            let planted = planted.join().expect("the planted copy's build");
            (
                plain,
                planted,
                asserted.join().expect("the planted copy's check"),
            )
        });
        fs::remove_dir_all(&own).expect("the copies' directory is removed");
        plain.expect("the copy with no plant builds");
        assert_eq!(
            asserted,
            Ok(()),
            "the planted copy with debug assertions on"
        );
        let refused = planted.expect_err("the planted copy builds");
        let named = |line| str::split_once(line, "error[E0080]: evaluation panicked: ");
        let named: Vec<&str> = refused
            .lines()
            .filter_map(named)
            .map(|(_, row)| row)
            .collect();
        assert_eq!(
            named,
            ["field kestrike_counters_record busy offset 8 width 8"],
            "the rows the compiler names in the planted copy's build: {refused}"
        );
    }

    /// A shared object that answers `answer` to the version call, linked
    /// into `directory` under `name` with `soname` as the name it records,
    /// or with none.
    fn planted(directory: &Path, name: &str, soname: Option<&str>, answer: u32) -> PathBuf {
        let (compiler, language) = LANGUAGES[0];
        let (source, object) = (directory.join("planted.c"), directory.join(name));
        let text = format!(
            "#include <stdint.h>\nuint32_t kestrike_version(void) {{ return {answer}; }}\n"
        );
        fs::write(&source, text).expect("the planted object's source");
        let mut link = Command::new(compiler);
        link.args(language).args(STRICT).args(["-shared", "-fPIC"]);
        link.args(soname.map(|soname| format!("-Wl,-soname,{soname}")));
        shipped::output(link.arg(&source).arg("-o").arg(&object));
        object
    }

    /// A linked probe is held to the file it was linked against, by the
    /// name it needs and by the file its loader maps, and not by its run
    /// path. Of two objects in one directory, one under the library's name
    /// that records another name and one under that other name, a probe
    /// linked against the first needs the second, and the loader gives it
    /// the second's call: the helper refuses the probe by the name it
    /// needs. And a probe linked against one of two objects of one name
    /// and one text, in two directories, is held to the one and refused
    /// for the other, a file of another number. A helper that trusts the
    /// run path reports the other file's answer as the library's.
    #[test]
    fn a_linked_probe_is_held_to_the_file_its_loader_maps() {
        let own = shipped::own_dir("abi");
        let (compiler, language) = LANGUAGES[0];
        let probe = |library: &Path| {
            written(&table(&[], &[""; 0]), |source| {
                let mut compile = Command::new(compiler);
                compile.args(language).args(STRICT).arg("-I").arg(include());
                let link = ["-lkestrike_c"];
                shipped::compiled(library, "abi", "table", compile.arg(source), &link)
            })
        };
        let directory = |name: &str| {
            let directory = own.join(name);
            fs::create_dir(&directory).expect("a directory of planted objects");
            directory
        };
        let renamed = directory("renamed");
        let older = planted(&renamed, "libolder.so", Some("libolder.so"), 2);
        let library = planted(&renamed, shipped::LIBRARY, Some("libolder.so"), 1);
        let (built, binary) = probe(&library);
        let refused = shipped::answers(&binary, &library).expect_err("a probe of another name");
        assert!(refused.contains("needs [\"libolder.so\""), "{refused}");
        let printed = shipped::output(Command::new(&binary).env_clear());
        assert!(
            printed.ends_with("kestrike_version() 2\n") && older.is_file(),
            "the loader gives the probe the other object's call: {printed}"
        );
        fs::remove_dir_all(&built).expect("the probe's directory is removed");
        let [first, second] = ["first", "second"].map(|name| {
            planted(
                &directory(name),
                shipped::LIBRARY,
                Some(shipped::LIBRARY),
                1,
            )
        });
        let (built, binary) = probe(&first);
        assert_eq!(shipped::answers(&binary, &first), Ok(()));
        let refused = shipped::answers(&binary, &second).expect_err("another file of the name");
        assert!(refused.starts_with("the loader maps ["), "{refused}");
        fs::remove_dir_all(&built).expect("the probe's directory is removed");
        fs::remove_dir_all(&own).expect("the case's directory is removed");
    }

    /// A file's digest is of its bytes, whatever its name: a file whose
    /// name holds a backslash, with the bytes `abc`, reads the digest that
    /// the standard's first test vector gives for them. A reader that names
    /// the file to `sha256sum` takes the mark the tool sets ahead of such a
    /// line for the digest's first letter.
    #[test]
    fn a_file_whose_name_holds_a_backslash_reads_the_digest_of_its_bytes() {
        let own = shipped::own_dir("abi");
        let marked = own.join("a\\b");
        fs::write(&marked, "abc").expect("the file is written");
        let vector = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(digest::sha256(&marked), vector);
        fs::remove_dir_all(&own).expect("the case's directory is removed");
    }
}

/// The cases of the table of values, which stand beside the two pins under
/// their own names, and their control.
mod table {
    use super::{
        CALLS, EXPORTS, GENERATION, LANGUAGES, LITERAL, Outcome, Refusal, VALUES, Value, compiled,
        compiler_reads, every_member_has_its_reading, header, items, read, read_alike, root,
        rust_reads, stated, table, written,
    };

    /// Rust reads the table as the library's own: each value that a Rust
    /// item holds is its row's number, the version call's answer is the
    /// generation's, and each exported item's own types spell its row.
    #[test]
    fn rust_reads_each_value_and_each_call_of_the_table_as_the_library_s_own() {
        assert_eq!(rust_reads(VALUES), Ok(()));
        let generation = VALUES.iter().find(|(name, ..)| *name == GENERATION);
        let generation = generation.expect("the table holds the generation").1;
        assert_eq!(read(root::kestrike_version()), generation);
        assert_eq!(items(), CALLS);
    }

    /// Each compiler reads the table from the header: the table's probe,
    /// linked against the shipped library, prints each value's number, the
    /// initializer's second head word and the version call's answer as the
    /// table holds them, and compiles with a pointer of each call's row
    /// held to the header's declaration.
    #[test]
    fn c_and_cpp_read_each_value_and_each_call_of_the_table_from_the_header() {
        let text = table(VALUES, &CALLS);
        for (compiler, language) in LANGUAGES {
            let printed = compiler_reads(compiler, &language, &text);
            assert_eq!(read_alike(&printed, VALUES), Ok(()), "{compiler}");
        }
    }

    /// The table holds a row for every number the header defines, in the
    /// header's order, and a call's row for every name of the committed
    /// list; zero is the number of `KESTRIKE_OK` alone.
    #[test]
    fn the_table_holds_every_number_the_header_defines_and_every_exported_name_s_call() {
        let names: Vec<String> = VALUES.iter().map(|(name, ..)| (*name).to_owned()).collect();
        assert_eq!(stated(&header()), Ok(names));
        let zero = VALUES.iter().filter(|(_, number, _)| *number == 0);
        let zero: Vec<&str> = zero.map(|(name, ..)| *name).collect();
        assert_eq!(zero, ["KESTRIKE_OK"]);
        let literal = VALUES.iter().filter(|(.., rust)| rust.is_none());
        let literal: Vec<&str> = literal.map(|(name, ..)| *name).collect();
        assert_eq!(literal, LITERAL);
        every_member_has_its_reading(Outcome::Complete, Refusal::Busy);
        let named = CALLS
            .iter()
            .filter_map(|row| row.split_once(' ')?.1.split_once('('));
        let called: Vec<&str> = named.map(|(name, _)| name).collect();
        assert_eq!(called, EXPORTS);
    }

    /// A planted row reads red in each reader. A call's row with one
    /// parameter's width changed is not the row its exported item spells,
    /// and neither compiler takes the probe that holds it, nor one whose
    /// call is a variable that points to a function, while both take the
    /// committed rows' probe. A table in which the busy cause and the
    /// invalid cause exchange their numbers is not what Rust reads and not
    /// what either compiler's build of that table's probe prints. The
    /// reader of the header's numbers refuses a directive of another form.
    #[test]
    fn control_a_planted_row_reads_red_in_each_reader() {
        for other in [
            "#undef KESTRIKE_OK",
            "#define KESTRIKE_OK (0)",
            "#if 0",
            "# define A 1",
            "#include \"more.h\"",
            "#ifdef KESTRIKE_WIDE",
            "//",
            "%:",
        ] {
            let refused = stated(&format!("{}\n{other}\n", header())).expect_err(other);
            assert!(refused.contains(other), "{refused}");
        }
        let stated = "const uint8_t *, uint32_t, uint64_t *)";
        let widened =
            |row: &&str| row.replacen(stated, "const uint8_t *, uint64_t, uint64_t *)", 1);
        let planted: Vec<String> = CALLS.iter().map(widened).collect();
        assert_ne!(planted, CALLS, "a row states `{stated}`");
        assert_ne!(items(), planted);
        let (committed, planted) = (table(VALUES, &CALLS), table(VALUES, &planted));
        let variable = "#include <kestrike.h>\n#define kestrike_version held\nstatic uint32_t (*held)(void);\n";
        let variable = committed.replacen("#include <kestrike.h>\n", variable, 1);
        let exchanged = |&(name, number, rust): &Value| match name {
            "KESTRIKE_CAUSE_BUSY" => (name, 2, rust),
            "KESTRIKE_CAUSE_INVALID" => (name, 1, rust),
            _ => (name, number, rust),
        };
        let exchanged: Vec<Value> = VALUES.iter().map(exchanged).collect();
        let refused = "Rust reads KESTRIKE_CAUSE_BUSY as 1 where the table holds 2, KESTRIKE_CAUSE_INVALID as 2 where the table holds 1";
        assert_eq!(rust_reads(&exchanged), Err(refused.to_owned()));
        for (compiler, language) in LANGUAGES {
            let taken = |text: &str| written(text, |source| compiled(compiler, &language, source));
            assert_eq!(taken(&committed), Ok(()), "{compiler}");
            let refused = taken(&planted).expect_err("a row with another width");
            assert!(
                refused.contains("kestrike_lent_write"),
                "{compiler}: {refused}"
            );
            let refused = taken(&variable).expect_err("a variable in a call's place");
            assert!(refused.contains("(**)"), "{compiler}: {refused}");
            let printed = compiler_reads(compiler, &language, &table(&exchanged, &CALLS));
            let refused = read_alike(&printed, &exchanged).expect_err("exchanged numbers");
            assert!(
                refused.contains("`KESTRIKE_CAUSE_BUSY 1`"),
                "{compiler}: {refused}"
            );
            let short = printed
                .trim_end()
                .rsplit_once('\n')
                .map_or("", |(ahead, _)| ahead);
            let lacking = Err("the probe printed no line `kestrike_version()`".to_owned());
            assert_eq!(read_alike(short, VALUES), lacking, "{compiler}");
            let other = read_alike(&printed.replacen(" 0\n", " +0\n", 1), VALUES);
            assert!(other.is_err_and(|other| other.contains("`KESTRIKE_OK +0`")));
        }
    }
}
