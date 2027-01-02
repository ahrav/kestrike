//! The cases hold the barrier rules to `rules_recorded.json`, whose first member names the commit,
//! the blobs and the interpreter's release the rows were recorded under, and hold two vectors of the
//! rules by hand: the decoder's words and the declarations a declaration file refuses.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::test_support::{
    DSB_SY, ISH, ISHLD, ISHST, NOP, NSH, NSHLD, Planted, RET, SY, Shape, array, elf, get, object,
    string,
};
use super::{
    Class, End, Function, Judgment, LIMITS, Malformed, Order, Site, call_offset, declared, decode,
    functions, judge, judge_site, load_declaration, sections, site_extent, sufficient, word_value,
};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::red_green::tree::blob_id;
use crate::text::{Text, text};

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("rules_recorded.json")).expect("the recorded file is JSON")
});

const SITES: &str = r#"[{"site": "begin", "symbol": "begin", "order": "release"},
    {"site": "run", "symbol": "run", "order": "acquire"}]"#;

fn integer(value: &Value) -> i128 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("an integer of i128"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn rows(key: &str) -> &'static [Value] {
    array(get(&RECORDED, key))
}

fn name(row: &Value) -> &str {
    string(get(row, "name"))
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("a hexadecimal byte"))
        .collect()
}

fn sites(value: &Value) -> Vec<Site> {
    if array(value).is_empty() {
        return Vec::new();
    }
    declared(value).expect("the recorded sites are declared")
}

fn default_sites() -> Vec<Site> {
    sites(&json::parse(SITES).expect("the sites are JSON"))
}

/// The judgment as the recorder writes the script's return value.
fn judged(judgment: &Judgment) -> Value {
    let mut value = Object::new();
    value.insert("code", Value::Integer(u64::from(judgment.code()).into()));
    value.insert("entries", Value::Array(judgment.entries().to_vec()));
    value.insert("credited", Value::Bool(judgment.credited()));
    Value::Object(value)
}

/// The checkout's top, two levels above the package.
fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Writes `bytes` to a new file `name` of `scratch`, created exclusively at mode 0600.
fn planted(scratch: &Scratch, name: &str, bytes: &[u8]) -> PathBuf {
    let path = scratch.0.join(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .expect("the scratch file is new");
    file.write_all(bytes)
        .expect("the scratch file takes its bytes");
    path
}

#[test]
fn each_decoder_vector_meets_the_acquire_and_release_rules() {
    let vectors = [
        (ISH, true, true),
        (SY, true, true),
        (ISHLD, true, false),
        (ISHST, false, false),
        (NSHLD, false, false),
        (NSH, false, false),
        (NOP, false, false),
        (DSB_SY, false, false),
        (RET, false, false),
    ];
    for (word, acquire, release) in vectors {
        assert_eq!(sufficient(Order::Acquire, word), acquire, "{word:#x}");
        assert_eq!(sufficient(Order::Release, word), release, "{word:#x}");
    }
    let names = [ISH, SY, ISHLD, ISHST, NSHLD, NSH].map(decode);
    let expected = [
        "DMB ISH",
        "DMB SY",
        "DMB ISHLD",
        "DMB ISHST",
        "DMB NSHLD",
        "DMB NSH",
    ];
    assert_eq!(names, expected.map(|name| Some(name.to_owned())));
    assert_eq!(decode(NOP), None);
    assert_eq!(decode(DSB_SY), None);
}

#[test]
fn the_declaration_needs_unique_named_sites_with_an_order() {
    let scratch = Scratch::new("scan-barriers-declaration");
    let refused = [
        r#"[]"#,
        r#"[{"site": "a", "symbol": "s", "order": "seqcst"}]"#,
        r#"[{"site": "a", "symbol": "s", "order": "release"}, {"site": "b", "symbol": "s", "order": "release"}]"#,
        r#"[{"site": "a", "order": "release"}]"#,
        r#"[{"site": "a", "symbol": "", "order": "release"}]"#,
        r#"[{"site": "a", "symbol": 5, "order": "release"}]"#,
        r#"["a"]"#,
        r#"[{"symbol": "s", "order": "release"}]"#,
        r#"[{"site": "a", "symbol": "s", "order": "release"}, {"site": "a", "symbol": "t", "order": "release"}]"#,
    ];
    for (index, sites) in refused.iter().enumerate() {
        let content = format!(r#"{{"sites": {sites}}}"#);
        let path = planted(
            &scratch,
            &format!("expected-{index}.json"),
            content.as_bytes(),
        );
        assert!(
            matches!(load_declaration(&path), Err(End::Refused(_))),
            "{sites}"
        );
    }
    let committed = load_declaration(&top().join("verification/barriers/expected.json"))
        .expect("the committed declaration is declared");
    let orders: Vec<Order> = committed.iter().map(Site::order).collect();
    assert_eq!(
        orders,
        [
            Order::Release,
            Order::Release,
            Order::Acquire,
            Order::Acquire
        ]
    );
}

#[test]
fn the_limits_are_the_recorded_limits() {
    let recorded: Vec<&str> = rows("limits").iter().map(string).collect();
    assert_eq!(recorded, LIMITS);
}

#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    let script = match fs::read(top().join("scripts/scan-barriers.py")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("scripts/scan-barriers.py: {error}"),
    };
    let blob = blob_id::<Sha1>(&script);
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scan_barriers");
    let mut names: Vec<OsString> = fs::read_dir(&directory)
        .expect("the module's directory lists")
        .map(|entry| entry.expect("the module's directory lists").file_name())
        .filter(|name| name.as_bytes().ends_with(b"_recorded.json"))
        .collect();
    names.sort();
    assert!(
        names.contains(&OsString::from("rules_recorded.json")),
        "{names:?}"
    );
    for name in names {
        let content = fs::read_to_string(directory.join(&name)).expect("a recorded document reads");
        let document = json::parse(&content).expect("a recorded document is JSON");
        let (first, head) = object(&document)
            .iter()
            .next()
            .expect("a document has members");
        assert_eq!(*first, "recorded", "{name:?}");
        assert_eq!(string(get(head, "script")), blob, "{name:?}");
    }
}

#[test]
fn each_recorded_word_decodes_branches_and_suffices_as_recorded() {
    for row in rows("words") {
        let word = u32::try_from(integer(get(row, "word"))).expect("a 32-bit word");
        let decoded = match get(row, "decode") {
            Value::Null => None,
            name => Some(string(name).to_owned()),
        };
        assert_eq!(decode(word), decoded, "{word:#x}");
        let offset = match get(row, "call_offset") {
            Value::Null => None,
            offset => Some(integer(offset)),
        };
        assert_eq!(call_offset(word).map(i128::from), offset, "{word:#x}");
        for (order, key) in [(Order::Acquire, "acquire"), (Order::Release, "release")] {
            let found = Value::Bool(sufficient(order, word));
            assert_eq!(&found, get(row, key), "{word:#x} {key}");
        }
    }
}

/// The image [`elf`] builds from a row's recorded arguments.
fn built(build: &Value) -> Vec<u8> {
    let planted: Vec<Planted> = array(get(build, "functions"))
        .iter()
        .map(|function| {
            let parts = array(function);
            assert!(matches!(parts.len(), 2 | 4), "{parts:?}");
            let words: Vec<u32> = array(&parts[1])
                .iter()
                .map(|word| u32::try_from(integer(word)).expect("a 32-bit word"))
                .collect();
            let planted = Planted::new(string(&parts[0]), &words);
            match parts {
                [_, _, address, size] => planted.at(
                    u64::try_from(integer(address)).expect("a 64-bit address"),
                    u64::try_from(integer(size)).expect("a 64-bit size"),
                ),
                _ => planted,
            }
        })
        .collect();
    let mut shape = Shape::default();
    for (key, value) in object(build).iter() {
        let number = || integer(value);
        match key.to_str().expect("a recorded key") {
            "functions" => {}
            "machine" => shape.machine = u16::try_from(number()).expect("a machine"),
            "kind" => shape.kind = u16::try_from(number()).expect("a type"),
            "flags" => shape.flags = u64::try_from(number()).expect("flags"),
            "data" => shape.data = u8::try_from(number()).expect("a byte order"),
            "truncate" => shape.truncate = usize::try_from(number()).expect("a length"),
            "text_offset" => {
                shape.text_offset = Some(u64::try_from(number()).expect("an offset"));
            }
            other => panic!("the builder takes no argument {other}"),
        }
    }
    elf(&planted, shape)
}

fn number(value: u64) -> Value {
    Value::Integer(value.into())
}

#[test]
fn each_recorded_image_gets_the_recorded_tables_extents_and_judgment() {
    for row in rows("images") {
        let declared_sites = sites(get(row, "sites"));
        let row_name = name(row);
        let image = unhex(string(get(row, "image")));
        match get(row, "build") {
            Value::Null => {}
            build => assert_eq!(
                built(build),
                image,
                "{row_name}: the builder writes the recorded image"
            ),
        }
        let machines: Vec<u16> = array(get(row, "machines"))
            .iter()
            .map(|machine| u16::try_from(integer(machine)).expect("a machine"))
            .collect();
        let recorded = get(row, "sections");
        let headers = match sections(&image, &machines) {
            Err(refusal) => {
                assert_eq!(
                    *refusal.sentence(),
                    string(get(recorded, "refused")),
                    "{row_name}"
                );
                continue;
            }
            Ok(headers) => headers,
        };
        let shown: Vec<Value> = headers
            .iter()
            .map(|header| {
                let mut fields = Object::new();
                fields.insert("type", number(u64::from(header.kind())));
                fields.insert("flags", number(header.flags()));
                fields.insert("addr", number(header.addr()));
                fields.insert("offset", number(header.offset()));
                fields.insert("size", number(header.size()));
                fields.insert("link", number(u64::from(header.link())));
                Value::Object(fields)
            })
            .collect();
        assert_eq!(
            array(get(recorded, "value")),
            shown,
            "{row_name}: the headers"
        );
        let recorded = get(row, "functions");
        let symbols = match functions(&image, &headers) {
            Err(refusal) => {
                assert_eq!(
                    *refusal.sentence(),
                    string(get(recorded, "refused")),
                    "{row_name}"
                );
                continue;
            }
            Ok(symbols) => symbols,
        };
        let shown: Vec<Value> = symbols
            .iter()
            .map(|symbol| {
                Value::Array(vec![
                    Value::String(Text::from(symbol.name())),
                    number(u64::from(symbol.shndx())),
                    number(symbol.value()),
                    number(symbol.size()),
                ])
            })
            .collect();
        assert_eq!(
            array(get(recorded, "value")),
            shown,
            "{row_name}: the functions"
        );
        judged_image(row, &image, &headers, &symbols, &declared_sites);
    }
}

/// Checks site extents using the row's demangled names and compares the library's judgment with the
/// recorded judgment.
fn judged_image(
    row: &Value,
    image: &[u8],
    headers: &[super::Header],
    symbols: &[Function],
    declared_sites: &[Site],
) {
    let row_name = name(row);
    let names: Vec<Text> = array(get(row, "names"))
        .iter()
        .map(|name| Text::from(string(name)))
        .collect();
    assert_eq!(
        names.len(),
        symbols.len(),
        "{row_name}: one name per function"
    );
    let mut by_name: HashMap<&Text, Vec<&Function>> = HashMap::new();
    let mut addresses = HashMap::new();
    for (symbol, demangled) in symbols.iter().zip(&names) {
        by_name.entry(demangled).or_default().push(symbol);
        addresses.insert(symbol.value(), demangled.clone());
    }
    let recorded = get(row, "extents");
    assert_eq!(
        string(get(recorded, "sha256")),
        python::hexdigest(image),
        "{row_name}"
    );
    let extents = object(get(recorded, "sites"));
    for site in declared_sites {
        let matches = by_name.get(site.symbol()).map_or(&[][..], Vec::as_slice);
        let extent = site_extent(image, headers, site, matches, &addresses);
        let expected = extents.get_text(site.site()).expect("a recorded extent");
        assert_eq!(
            &extent,
            expected,
            "{row_name}: the extent of {}",
            site.site()
        );
    }
    let judgment = judge(recorded, declared_sites).expect("a recorded scan's record is judged");
    assert_eq!(
        judged(&judgment),
        *get(row, "judged"),
        "{row_name}: the judgment"
    );
}

/// The classes Python raised at a recorded declaration, each a [`End::Fault`] of the library: the
/// recursion limit of the JSON reader, and an unhashable `order`.
const DECLARATION_FAULTS: [&str; 2] = ["RecursionError", "TypeError"];

/// The planted edits of a passing record that a judgment refuses as malformed.
const PLANTED_SHAPES: [&str; 7] = [
    "T:318 machine",
    "T:318 no machine",
    "T:318 float size",
    "T:318 words past the size",
    "T:318 unaligned address",
    "T:318 address no hex",
    "T:318 calls no list",
];

#[test]
fn each_recorded_declaration_gets_the_recorded_sites_or_refusal() {
    let scratch = Scratch::new("scan-barriers-declarations");
    for (index, row) in rows("declarations").iter().enumerate() {
        let row_name = name(row);
        let fields = object(row);
        let input = (
            fields.get("directory"),
            fields.get("bytes"),
            fields.get("text"),
        );
        let path = match input {
            (Some(Value::Bool(true)), None, Some(Value::Null)) => scratch.0.clone(),
            (None, Some(bytes), None) => {
                planted(&scratch, &format!("{index}.json"), &unhex(string(bytes)))
            }
            (None, None, Some(Value::Null)) => scratch.0.join(format!("{index}-absent.json")),
            (None, None, Some(text)) => {
                planted(&scratch, &format!("{index}.json"), string(text).as_bytes())
            }
            other => panic!("{row_name}: no input of a declaration row: {other:?}"),
        };
        let path = match fields.get("suffix") {
            Some(suffix) => {
                let mut spelled = path.into_os_string();
                spelled.push(string(suffix));
                PathBuf::from(spelled)
            }
            None => path,
        };
        let answer = object(get(row, "answer"));
        match (
            load_declaration(&path),
            answer.iter().next().expect("an answer"),
        ) {
            (Ok(found), (key, value)) if *key == "value" => {
                let found: Vec<Value> = found
                    .iter()
                    .map(|site| Value::Object(site.object().clone()))
                    .collect();
                assert_eq!(found, array(value), "{row_name}");
            }
            (Err(End::Refused(refusal)), (key, value)) if *key == "refused" => {
                let recorded = string(value);
                let prefix = "unreadable declaration <path>: ";
                if recorded.starts_with(prefix) {
                    let own = text!(
                        "unreadable declaration ",
                        Text::from_os(path.as_os_str()),
                        ": "
                    );
                    let sentence = refusal.sentence();
                    assert!(sentence.starts_with(&own), "{row_name}: {sentence}");
                } else {
                    assert_eq!(*refusal.sentence(), recorded, "{row_name}");
                }
            }
            (Err(End::Fault(fault)), (key, value)) if *key == "raised" => {
                assert!(DECLARATION_FAULTS.contains(&string(value)), "{row_name}");
                assert_eq!(fault.class().name(), string(value), "{row_name}");
            }
            (outcome, recorded) => panic!("{row_name}: {outcome:?} for the recorded {recorded:?}"),
        }
    }
}

#[test]
fn each_recorded_record_gets_the_recorded_judgment() {
    for row in rows("judged") {
        let row_name = name(row);
        let declared_sites = sites(get(row, "sites"));
        let answer = object(get(row, "answer"));
        let outcome = judge(get(row, "extents"), &declared_sites);
        match (outcome, answer.iter().next().expect("an answer")) {
            (Ok(judgment), (key, value)) if *key == "value" => {
                assert_eq!(judged(&judgment), *value, "{row_name}");
            }
            (Err(Malformed::Sentence(sentence)), (key, value)) if *key == "malformed" => {
                assert_eq!(sentence, string(value), "{row_name}");
                let end = Malformed::Sentence(sentence.clone()).end();
                assert!(
                    matches!(&end, End::Refused(refusal) if *refusal.sentence() == sentence),
                    "{row_name}"
                );
            }
            (Err(malformed @ Malformed::Raised(..)), (key, value)) if *key == "raised" => {
                assert_eq!(malformed.class().name(), string(value), "{row_name}");
                let statement = Text::from(malformed.to_string());
                match malformed.end() {
                    End::Refused(refusal) => {
                        assert_eq!(string(value), "ValueError", "{row_name}");
                        assert_eq!(*refusal.sentence(), statement, "{row_name}");
                    }
                    End::Fault(fault) => {
                        assert_ne!(string(value), "ValueError", "{row_name}");
                        assert_eq!(fault.class().name(), string(value), "{row_name}");
                        assert_eq!(*fault.statement(), statement, "{row_name}");
                    }
                }
            }
            (outcome, recorded) => panic!("{row_name}: {outcome:?} for the recorded {recorded:?}"),
        }
    }
}

fn row_named(key: &str, wanted: &str) -> &'static Value {
    rows(key)
        .iter()
        .find(|row| name(row) == wanted)
        .unwrap_or_else(|| panic!("the row {wanted} is recorded"))
}

#[test]
fn the_planted_failures_judge_fail_and_the_planted_shapes_malformed() {
    let failing = [
        ("T:112 a site lists the functions it calls", "begin"),
        ("T:119 an acquire-only barrier at a release site", "begin"),
        ("T:126 weak barriers at the acquire site", "run"),
        ("T:131 a barrier in the following symbol", "begin"),
        ("T:136 a barrier past a short symbol size", "begin"),
        ("T:284 the command's verdict", "run"),
        ("T:294 the extents record judged again", "run"),
    ];
    let declared_sites = default_sites();
    for (row_name, site) in failing {
        let row = row_named("images", row_name);
        let judgment = judge(get(row, "extents"), &declared_sites).expect("the record is judged");
        for entries in [
            array(get(get(row, "judged"), "entries")),
            judgment.entries(),
        ] {
            let entry = entries
                .iter()
                .find(|entry| string(get(entry, "site")) == site)
                .expect("an entry for the site");
            assert_eq!(string(get(entry, "verdict")), "fail", "{row_name}");
        }
    }
    let malformed: Vec<&Value> = rows("judged")
        .iter()
        .filter(|row| name(row).starts_with("T:318 "))
        .collect();
    let names: Vec<&str> = malformed.iter().map(|row| name(row)).collect();
    assert_eq!(names, PLANTED_SHAPES);
    for row in malformed {
        assert!(
            object(get(row, "answer")).get("malformed").is_some(),
            "{}",
            name(row)
        );
        let declared_sites = sites(get(row, "sites"));
        let outcome = judge(get(row, "extents"), &declared_sites);
        assert!(
            matches!(outcome, Err(Malformed::Sentence(_))),
            "{}",
            name(row)
        );
    }
}

#[test]
fn a_site_s_least_count_is_an_integer_from_1_to_64_and_fewer_sufficient_words_fail_the_site() {
    let sites = |least: &str| {
        let text = format!(r#"[{{"site": "a", "symbol": "s", "order": "acquire"{least}}}]"#);
        json::parse(&text).expect("the sites parse")
    };
    for least in [
        r#", "least": 0"#,
        r#", "least": 65"#,
        r#", "least": -1"#,
        r#", "least": "3""#,
        r#", "least": 3.0"#,
        r#", "least": null"#,
        r#", "least": true"#,
        r#", "least": [3]"#,
    ] {
        assert!(
            matches!(declared(&sites(least)), Err(End::Refused(_))),
            "{least}"
        );
    }
    assert_eq!(declared(&sites("")).expect("declared")[0].least(), 1);
    assert_eq!(
        declared(&sites(r#", "least": 64"#)).expect("declared")[0].least(),
        64
    );
    let declared_sites = declared(&sites(r#", "least": 3"#)).expect("declared");
    let site = &declared_sites[0];
    assert_eq!(site.least(), 3);
    let judged = |words: &[&str]| {
        let quoted: Vec<String> = words.iter().map(|word| format!("\"{word}\"")).collect();
        let text = format!(
            r#"{{"address": "0x1000", "size": {}, "calls": [], "words": [{}]}}"#,
            4 * words.len(),
            quoted.join(", ")
        );
        let entry = judge_site(site, &json::parse(&text).expect("the extent parses"))
            .expect("the extent is judged");
        let entry = object(&entry);
        (
            json::line(entry.get("verdict").expect("a verdict")),
            json::line(entry.get("reason").expect("a reason")),
        )
    };
    let (load, store, nop) = ("0xd50339bf", "0xd5033abf", "0xd503201f");
    for (words, verdict, reason) in [
        (&[nop, load, load, load][..], "\"pass\"", "null"),
        (&[load, load, load, load][..], "\"pass\"", "null"),
        (
            &[nop, load, load][..],
            "\"fail\"",
            "\"2 acquire barriers among 2 DMB words, and 3 are asked\"",
        ),
        (
            &[load, store, load][..],
            "\"fail\"",
            "\"2 acquire barriers among 3 DMB words, and 3 are asked\"",
        ),
        (
            &[nop, store][..],
            "\"fail\"",
            "\"no acquire barrier among 1 DMB words\"",
        ),
    ] {
        assert_eq!(
            judged(words),
            (verdict.to_owned(), reason.to_owned()),
            "{words:?}"
        );
    }
}

#[test]
fn judge_site_judges_a_record_with_no_default_for_a_false_one() {
    let declared_sites = default_sites();
    let begin = &declared_sites[0];
    let empty = judge_site(begin, &Value::Object(Object::new()));
    assert!(
        matches!(&empty, Err(Malformed::Raised(Class::KeyError, statement))
            if statement.ends_with(&Text::from("holds no member size"))),
        "{empty:?}"
    );
    let null = judge_site(begin, &Value::Null);
    assert!(
        matches!(&null, Err(Malformed::Raised(Class::TypeError, _))),
        "{null:?}"
    );
    let row = row_named("images", "T:100 sufficient barriers in every extent");
    let extent = get(get(get(row, "extents"), "sites"), "begin");
    let entry = judge_site(begin, extent).expect("the recorded extent is judged");
    assert_eq!(entry, array(get(get(row, "judged"), "entries"))[0]);
}

#[test]
fn the_first_bad_word_is_named_and_word_value_reads_each_form() {
    let row = row_named(
        "judged",
        "a word with two underscores behind its prefix ahead of two bad words",
    );
    let outcome = judge(get(row, "extents"), &sites(get(row, "sites")));
    assert!(
        matches!(&outcome, Err(Malformed::Raised(Class::ValueError, statement))
            if statement.contains(&Text::from("'0x__d5033bbf'"))),
        "{outcome:?}"
    );
    let forms = [
        ("0b1", Some(0xB1)),
        ("-0x0", Some(0)),
        ("0x\u{1FBF7}", Some(7)),
        ("0xffff_ffff", Some(u32::MAX)),
        ("0x1_0000_0000", None),
        ("-0x1", None),
    ];
    for (form, value) in forms {
        assert_eq!(word_value(&Text::from(form)), Ok(value), "{form:?}");
    }
    assert_eq!(
        word_value(&Text::from("0xg")),
        Err(Text::from("'0xg' is no hexadecimal literal"))
    );
    let long = "z".repeat(70);
    let cut = format!(
        "'{}' of 70 characters is no hexadecimal literal",
        "z".repeat(64)
    );
    assert_eq!(word_value(&Text::from(long.as_str())), Err(Text::from(cut)));
}

#[test]
fn the_machine_sentence_shows_the_first_64_characters_of_a_longer_machine() {
    let sentence = |machine: &str| {
        let extents = json::parse(&format!(r#"{{"machine": {machine}, "sites": {{}}}}"#))
            .expect("the record is JSON");
        match judge(&extents, &[]) {
            Err(Malformed::Sentence(sentence)) => sentence,
            other => panic!("{other:?}"),
        }
    };
    let shown = |preview: &str| {
        Text::from(format!(
            "the extents record names machine {preview} and no AArch64 executable digest"
        ))
    };
    let exact = "x".repeat(64);
    assert_eq!(
        sentence(&format!("\"{exact}\"")),
        shown(&format!("'{exact}'"))
    );
    assert_eq!(
        sentence(&format!("\"{}\"", "x".repeat(70))),
        shown(&format!("'{exact}' of 70 characters"))
    );
    let list = format!("[{}]", vec!["1"; 40].join(", "));
    assert_eq!(
        sentence(&list),
        shown(&format!("{} of 120 characters", &list[..64]))
    );
    assert_eq!(sentence("[1, 2]"), shown("[1, 2]"));
}

#[test]
fn a_declaration_path_reads_its_parent_component_through_the_file_system() {
    let scratch = Scratch::new("scan-barriers-parent");
    let real = scratch.0.join("real");
    for directory in [real.clone(), real.join("inner")] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the scratch directory is new");
    }
    let declared = |site: &str| {
        format!(r#"{{"sites": [{{"site": "{site}", "symbol": "s", "order": "release"}}]}}"#)
    };
    planted(&scratch, "decl.json", declared("top").as_bytes());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(real.join("decl.json"))
        .expect("the declaration is new");
    file.write_all(declared("real").as_bytes())
        .expect("the declaration takes its bytes");
    symlink(real.join("inner"), scratch.0.join("link")).expect("the link is new");
    let found = load_declaration(&scratch.0.join("link/../decl.json/."))
        .expect("the declaration the file system resolves is read");
    assert_eq!(*found[0].site(), "real");
}

#[test]
fn a_failed_close_behind_a_whole_read_refuses_the_declaration() {
    let scratch = Scratch::new("scan-barriers-close");
    let content = r#"{"sites": [{"site": "a", "symbol": "s", "order": "release"}]}"#;
    let path = planted(&scratch, "decl.json", content.as_bytes());
    let closed = super::declaration::loaded(&path, crate::fixtures::close);
    assert!(closed.is_ok(), "{closed:?}");
    let failing = |file| {
        crate::fixtures::close(file)?;
        Err(std::io::Error::from_raw_os_error(libc::EIO))
    };
    let refused = super::declaration::loaded(&path, failing);
    let prefix = text!(
        "unreadable declaration ",
        Text::from_os(path.as_os_str()),
        ": "
    );
    assert!(
        matches!(&refused, Err(End::Refused(refusal)) if refusal.sentence().starts_with(&prefix)),
        "{refused:?}"
    );
}

#[test]
fn a_refused_count_names_its_site_the_member_and_the_largest_count() {
    for least in ["0", "65", "\"3\"", "true", "3.0"] {
        let counted = format!(
            r#"{{"site": "counted", "symbol": "t", "order": "release", "least": {least}}}"#
        );
        let plain = r#"{"site": "plain", "symbol": "s", "order": "acquire"}"#;
        for text in [
            format!("[{plain}, {counted}]"),
            format!("[{counted}, {plain}]"),
        ] {
            let refusal = match declared(&json::parse(&text).expect("the sites parse")) {
                Err(End::Refused(refusal)) => refusal.sentence().to_string(),
                other => panic!("{text}: {other:?}"),
            };
            assert_eq!(
                refusal,
                "the declared site 'counted' asks a count `least` that is not written as an integer from 1 to 64",
                "{text}"
            );
        }
    }
}
