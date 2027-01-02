//! The decoder CLI prints each record kind's format line and fields under its key, exits 1 on a refused value and
//! exits 2 on a usage fault.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

#[path = "../src/scratch.rs"]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
mod local_fs;

#[path = "support/file_size_limit.rs"]
mod file_size_limit;

#[path = "support/format_set_word.rs"]
mod format_set_word;

#[path = "support/format_set_refusal.rs"]
mod format_set_refusal;

#[path = "support/written.rs"]
mod written;

#[path = "../src/storage/device/spdk/hardware_tests/cell/binding_tests/stand_in.rs"]
mod child_writer;

use file_size_limit::capped;
use kestrike::failover::records::{
    Ancestry, CoveragePage, Execution, LABEL_ID, Label, LabelState, PageFormat, Reach, Record,
    SHARD_MAX, ShardRecord, Suffix, TenureBinding, VolumeRecord,
};
use kestrike::storage::store::ITEM_LIMIT;
use written::{
    Written, census_value, instance, judged_receipt, page, receipt, shard_record, standby_record,
    volume_record,
};

const USAGE: &str = "usage: kestrike-record <key> < value, where <key> is shard#<shard>";
const NAMESPACE: &str = "07070707070707070707070707070707";

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-record"));
    command
        .env_clear()
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn decode(args: &[&str], input: &[u8]) -> Output {
    fed(&mut command(args), input).1
}

fn fed(command: &mut Command, input: &[u8]) -> (std::io::Result<()>, Output) {
    let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
    let written = child.stdin.take().unwrap().write_all(input);
    (written, child.wait_with_output().unwrap())
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const FORMAT_ID: [u8; 16] = [
    0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xf0, 0x01,
];

fn labelled(record: &ShardRecord, state: u8) -> Vec<u8> {
    let mut value = record.encode();
    let label = SHARD_MAX + 1;
    value[label] = state;
    value[label + 1..label + 1 + LABEL_ID].copy_from_slice(&FORMAT_ID);
    value
}

fn single_reach_value() -> Vec<u8> {
    let record = ShardRecord {
        spare: None,
        reach: Reach::Instance,
        binding: Some(TenureBinding {
            instance: instance(),
            execution: Execution::new([1, 2, 3, 4, 5, 6, 7, 8]),
        }),
        ..shard_record()
    };
    let value = labelled(&record, 1);
    let decoded = ShardRecord::decode(&value).unwrap();
    let id = decoded
        .label
        .map(|label: Label| (label.state, label.id.bytes()));
    assert_eq!(id, Some((LabelState::Pending, FORMAT_ID)));
    assert_eq!(decoded.binding, record.binding);
    value
}

fn shard_lines(format: u16, middle: &str, tail: &str) -> String {
    format!(
        "key: shard#7\nformat: {format}\nshard: 7\ngeneration: 3\nactive: vol-0a\nowner: 11\nattempts: 4\n\
         {middle}pages: 2\npage_cap: 4096\nnamespace: {NAMESPACE}\n{tail}"
    )
}

fn assert_prints(key: &str, value: &[u8], printed: &str) {
    let output = decode(&[key], value);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{key}: {stderr}");
    assert_eq!(text(&output.stdout), printed, "{key}");
    assert!(stderr.is_empty(), "{key}: {stderr}");
}

fn assert_refused(key: &str, output: &Output, expected: &str) {
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{key}: {stderr}");
    assert_eq!(stderr, expected, "{key}");
    assert!(output.stdout.is_empty(), "{key}: {}", text(&output.stdout));
}

#[test]
fn each_record_kind_prints_under_its_key_with_its_format_line() {
    let spare = "spare: vol-0b host 12\ncheckpoint: none\ncut: 0\n";
    let shared = "ancestry: 0\nstandby: none\nreach: shared\nlabel: none\nbinding: none\n";
    let shard = shard_lines(2, spare, shared);
    assert_prints("shard#7", &shard_record().encode(), &shard);
    let (exhid, other) = ("ab".repeat(16), "cd".repeat(16));
    let volume_lines = format!(
        "key: volume#vol-0a\nformat: 4\nvolume: vol-0a\nstate: active\nsource: provisioned\nlineage: none\n\
         modification: none\nlayout: units 64 slots 4 slot_units 3 entries 65\nnext: 3\nforced: false\n\
         fence: 0\nshard: 7\npairs: 2\npair: host 11 exhid {exhid} key epoch 1 incarnation 2 attach 1\n\
         pair: host 12 exhid {other} key epoch 1 incarnation 3 attach 2\n\
         events: 2\nevent: seq 1 attach host 11 era 2 instance i-0123456789abcdef0\n\
         event: seq 2 ended host 12 era 2 instance i-0a1b2c3d\n"
    );
    assert_prints("volume#vol-0a", &volume_record().encode(), &volume_lines);
    let page_lines = "key: page#7#1\nformat: 2\nfence: 9 generation 0 epoch 9\nsaturated: false\nentries: 40 bytes\n\
         bytes: 000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\n\
         bytes: 2021222324252627\n";
    assert_prints("page#7#1", &page().encode(), page_lines);
    // A page stored in format 1 prints that format on its first line and the same fields.
    let stored_earlier = CoveragePage {
        format: PageFormat::Prefix,
        ..page()
    };
    assert_prints(
        "page#7#1",
        &stored_earlier.encode(),
        &page_lines.replace("format: 2", "format: 1"),
    );
    let census_lines = "key: standbys#3\nformat: 1\nzone: 3\nslots: 2\n\
         slot: shard 7 generation 3 owner 11 attempts 4 host 12\n\
         slot: shard 9 generation 5 owner 21 attempts 2 host 22\n";
    assert_prints("standbys#3", &census_value(), census_lines);
    let receipt_lines = |format: u16, judged: &str| {
        format!(
            "key: replacement#7\nformat: {format}\nshard: 7\ngeneration: 4\nnamespace: {NAMESPACE}\n\
             layout: units 64 slots 4 slot_units 3 entries 65\nattempt: 2\nphase: created vol-0c\n\
             held: true\nreleased: false\nfence: none\njudged: {judged}\ncause: loss\ntoken: {}\n",
            receipt().token()
        )
    };
    let unjudged = receipt_lines(1, "none");
    assert_prints("replacement#7", &receipt().encode(), &unjudged);
    let judged = receipt_lines(3, "owner 11 attempts 4 label committed");
    assert_prints("replacement#7", &judged_receipt().encode(), &judged);
}

#[test]
fn a_page_value_prints_under_the_key_of_another_page() {
    let printed = decode(&["page#7#1"], &page().encode()).stdout;
    let elsewhere = decode(&["page#8#0"], &page().encode());
    assert_eq!(elsewhere.status.code(), Some(0));
    let expected = text(&printed).replacen("key: page#7#1", "key: page#8#0", 1);
    assert_eq!(text(&elsewhere.stdout), expected);
}

#[test]
fn shard_formats_2_3_and_4_print_their_format_label_and_binding() {
    let spare = "spare: vol-0b host 12\ncheckpoint: none\ncut: 0\n";
    let shared = "ancestry: 0\nstandby: none\nreach: shared\nlabel: none\nbinding: none\n";
    assert_prints(
        "shard#7",
        &shard_record().encode(),
        &shard_lines(2, spare, shared),
    );
    let three = shard_lines(
        3,
        "spare: vol-0b host 12\ncheckpoint: slot 1 session 12884901894 generation 3 epoch 6 capture 2 units 5\ncut: 100\n",
        "ancestry: 2\nsuffix: session 12884901894 generation 3 epoch 6 start 100 certified 150 end 200\n\
         suffix: session 12884901896 generation 3 epoch 8 start 200 certified 250 end 300\nstandby: 13\n\
         reach: shared\nlabel: none\nbinding: none\n",
    );
    assert_prints("shard#7", &standby_record().encode(), &three);
    let four = shard_lines(
        4,
        "spare: none\ncheckpoint: none\ncut: 0\n",
        "ancestry: 0\nstandby: none\nreach: instance\n\
         label: pending format 112233445566778899aabbccddeef001\n\
         binding: i-0123456789abcdef0 execution 0102030405060708\n",
    );
    assert_prints("shard#7", &single_reach_value(), &four);
}

#[test]
fn a_shard_record_whose_suffix_ends_at_two_to_the_32_prints_format_6_and_the_whole_end() {
    let session = (3 << 32) | 6;
    let record = ShardRecord {
        ancestry: Ancestry::new(&[Suffix {
            session,
            start: 100,
            certified: 150,
            end: 1 << 32,
        }])
        .unwrap(),
        ..standby_record()
    };
    let value = record.encode();
    let lines = |format: u16| {
        shard_lines(
            format,
            "spare: vol-0b host 12\ncheckpoint: slot 1 session 12884901894 generation 3 epoch 6 capture 2 units 5\ncut: 100\n",
            "ancestry: 1\nsuffix: session 12884901894 generation 3 epoch 6 start 100 certified 150 end 4294967296\nstandby: 13\n\
             reach: shared\nlabel: none\nbinding: none\n",
        )
    };
    assert_eq!(value.len(), 267);
    assert_prints("shard#7", &value, &lines(6));
    for (other, kind) in [(3u16, "Field"), (5, "Version"), (7, "Version")] {
        let mut refused = value.clone();
        refused[4..6].copy_from_slice(&other.to_be_bytes());
        let cause = match kind {
            "Version" => carried("a shard record", &refused),
            _ => String::new(),
        };
        let expected = format!(
            "kestrike-record: the 267 bytes do not decode as the record of shard#7: {kind}\n{cause}"
        );
        assert_refused("shard#7", &decode(&["shard#7"], &refused), &expected);
    }
}

#[test]
fn a_value_of_another_key_exits_1_naming_both_keys() {
    let cases = [
        (
            "shard#8",
            shard_record().encode(),
            "shard#7, not of shard#8",
        ),
        (
            "volume#vol-0b",
            volume_record().encode(),
            "volume#vol-0a, not of volume#vol-0b",
        ),
        (
            "standbys#4",
            census_value(),
            "standbys#3, not of standbys#4",
        ),
        (
            "replacement#8",
            receipt().encode(),
            "replacement#7, not of replacement#8",
        ),
    ];
    for (key, value, names) in cases {
        let expected = format!("kestrike-record: the value is the record of {names}\n");
        assert_refused(key, &decode(&[key], &value), &expected);
    }
}

#[test]
fn a_value_its_decoder_refuses_exits_1_with_the_refusal() {
    let record = shard_record().encode();
    let mut census = census_value();
    census[5] = 2;
    let mut page = page().encode();
    page[3] = b'X';
    let volume = volume_record().encode();
    let mut zero_shard = record.clone();
    zero_shard[6..10].fill(0);
    let cut = record[..record.len() - 1].to_vec();
    let mut longer = record.clone();
    longer.push(0);
    let cut_volume = volume[..volume.len() - 1].to_vec();
    let other = "kestrike-record: cause: the value opens with SHRD, the magic of a shard record, and the key names a \
                 replacement receipt\n\
                 kestrike-record: remedy: give the key of the item the value was read from, of the form \
                 shard#<shard>, where replacement#<shard> was given\n";
    let cases = [
        (
            "shard#7",
            cut.clone(),
            "Length",
            carried("a shard record", &cut),
        ),
        (
            "shard#7",
            longer.clone(),
            "Length",
            carried("a shard record", &longer),
        ),
        ("shard#7", record[..5].to_vec(), "Length", String::new()),
        ("shard#7", vec![0; ITEM_LIMIT], "Length", String::new()),
        ("replacement#7", record.clone(), "Length", other.to_owned()),
        (
            "standbys#3",
            census.clone(),
            "Version",
            carried("a standby census", &census),
        ),
        ("page#7#1", page, "Magic", String::new()),
        (
            "volume#vol-0a",
            cut_volume.clone(),
            "Length",
            carried("a volume record", &cut_volume),
        ),
        ("shard#7", zero_shard, "Field", String::new()),
    ];
    for (key, value, refusal, lines) in cases {
        let expected = format!(
            "kestrike-record: the {} bytes do not decode as the record of {key}: {refusal}\n{lines}",
            value.len()
        );
        assert_refused(key, &decode(&[key], &value), &expected);
    }
}

/// `carried` formats the cause and remedy lines for a refused `value` whose magic matches `name` and whose bytes
/// 4 and 5 hold its format field.
fn carried(name: &str, value: &[u8]) -> String {
    format!(
        "kestrike-record: cause: the value opens with the magic of {name} and its format field reads {}; this \
         build's decoder refuses a value of that format and {} bytes\n\
         kestrike-record: remedy: where a later build than this decoder's wrote the record, decode the value with \
         that build's decoder; where none did, the value is cut or damaged: keep it as read and escalate it\n",
        u16::from_be_bytes([value[4], value[5]]),
        value.len()
    )
}

const BASED_SHARD: &str = "kestrike-record: cause: standard input holds base64 text, whose bytes open with the magic of \
                           a shard record\n";
const DECODE_IT: &str = "kestrike-record: remedy: pass the text through base64 -d ahead of the command, as the example \
                         of kestrike-record --help does\n";

fn based(bytes: &[u8]) -> Vec<u8> {
    const SYMBOLS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = Vec::new();
    for group in bytes.chunks(3) {
        let mut word = [0u8; 4];
        word[1..=group.len()].copy_from_slice(group);
        let word = u32::from_be_bytes(word);
        for index in 0..4 {
            text.push(match index <= group.len() {
                true => SYMBOLS[(word >> (18 - 6 * index) & 63) as usize],
                false => b'=',
            });
        }
    }
    text
}

/// `wrapped` cuts `flat` into lines of `widths`, which hold the whole text, with a line feed between two lines.
fn wrapped(flat: &[u8], widths: &[usize]) -> Vec<u8> {
    let mut rest = flat;
    let cut = widths.iter().map(|&width| rest.split_off(..width).unwrap());
    let text = cut.collect::<Vec<_>>().join(&b'\n');
    assert!(rest.is_empty(), "premise: the lines hold the whole text");
    text
}

#[test]
fn a_value_still_in_base64_or_behind_a_line_feed_exits_1_naming_the_slip() {
    let record = shard_record().encode();
    let volume = volume_record().encode();
    let length = |len: usize| {
        format!("kestrike-record: the {len} bytes do not decode as the record of shard#7: Length\n")
    };
    let mut fed = record.clone();
    fed.push(b'\n');
    let mut based_line = based(&record);
    based_line.push(b'\n');
    let cases = [
        (based(&record), BASED_SHARD, DECODE_IT),
        (based_line, BASED_SHARD, DECODE_IT),
        (
            based(&volume),
            "kestrike-record: cause: standard input holds base64 text, whose bytes open with the magic of a volume \
             record\n",
            DECODE_IT,
        ),
        (
            fed,
            "kestrike-record: cause: the value decodes as a shard record without its last byte, a line feed\n",
            "kestrike-record: remedy: give standard input the item's val bytes with no line feed behind them, as \
             base64 -d writes them\n",
        ),
    ];
    for (value, cause, remedy) in cases {
        let expected = format!("{}{cause}{remedy}", length(value.len()));
        assert_refused("shard#7", &decode(&["shard#7"], &value), &expected);
    }
    assert_refused("shard#7", &decode(&["shard#7"], b"x"), &length(1));
    let plain = based(&[0; 30]);
    assert_refused(
        "shard#7",
        &decode(&["shard#7"], &plain),
        &length(plain.len()),
    );
}

/// The remedy of base64 text stands for the lines that `base64` writes by itself: 76 symbols in each but the last,
/// and no more in the last. It rejects a hint that reads one line alone, and one that takes lines of other widths,
/// a byte that is no line feed at a line's end, an empty last line, a last line it does not read, or padding at the
/// end of an inner line.
#[test]
fn a_record_in_base64_lines_of_76_columns_keeps_the_remedy_of_one_line() {
    let record = shard_record().encode();
    let lines = |bytes: &[u8], widths: &[usize]| wrapped(&based(bytes), widths);
    let written = lines(&record, &[76, 76, 76, 76, 44]);
    let ended = [&written[..], b"\n"].concat();
    let emptied = [&ended[..], b"\n"].concat();
    let mut broken = written.clone();
    broken[77] = b'!';
    let mut unfed = written.clone();
    unfed[76] = b'!';
    let full = lines(&record[..228], &[76; 4]);
    let full_ended = [&full[..], b"\n"].concat();
    let full_emptied = [&full_ended[..], b"\n"].concat();
    let first = &written[..76];
    let unread = [first, b"\nAAA!"].concat();
    let padded = [&first[..72], b"QQ==\nAAAA"].concat();
    let remedy = [BASED_SHARD, DECODE_IT].concat();
    let cases = [
        ("lines of 76", written, &remedy[..]),
        ("a last line feed", ended, &remedy),
        ("a last line of 76", full, &remedy),
        ("a last line of 76 and a line feed", full_ended, &remedy),
        ("two line feeds behind a last line of 76", full_emptied, ""),
        ("an empty line behind the text", emptied, ""),
        ("a last line of 120", lines(&record, &[76, 76, 76, 120]), ""),
        ("lines of 72", lines(&record, &[72, 72, 72, 72, 60]), ""),
        (
            "lines of 75 behind the first",
            lines(&record, &[76, 75, 75, 75, 47]),
            "",
        ),
        (
            "a symbol outside the alphabet in the second line",
            broken,
            "",
        ),
        (
            "a symbol outside the alphabet in the first line feed's place",
            unfed,
            "",
        ),
        ("a symbol outside the alphabet in the last line", unread, ""),
        ("padding at the end of an inner line", padded, ""),
    ];
    for (case, value, hint) in cases {
        let refusal = format!(
            "kestrike-record: the {} bytes do not decode as the record of shard#7: Length\n{hint}",
            value.len()
        );
        assert_refused(case, &decode(&["shard#7"], &value), &refusal);
    }
}

fn hexed(bytes: &[u8], upper: bool) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|byte| match upper {
            true => format!("{byte:02X}").into_bytes(),
            false => format!("{byte:02x}").into_bytes(),
        })
        .collect()
}

/// The cause and the remedy behind the refusal of hexadecimal text whose bytes open with the magic of `spelled`.
fn undump(spelled: &str) -> String {
    format!(
        "kestrike-record: cause: standard input holds hexadecimal text, whose bytes open with the magic of \
         {spelled}\nkestrike-record: remedy: give standard input the bytes that base64 -d writes from the item's \
         val, with no hexadecimal dump between them and the command, as the example of kestrike-record --help \
         does\n"
    )
}

#[test]
fn a_value_in_hexadecimal_text_exits_1_naming_the_slip() {
    let record = shard_record().encode();
    let volume = volume_record().encode();
    let length = |len: usize| {
        format!("kestrike-record: the {len} bytes do not decode as the record of shard#7: Length\n")
    };
    let mut upper_line = hexed(&record, true);
    upper_line.push(b'\n');
    let cases = [
        (hexed(&record, false), "a shard record"),
        (upper_line, "a shard record"),
        (hexed(&volume, false), "a volume record"),
    ];
    for (value, spelled) in cases {
        let expected = format!("{}{}", length(value.len()), undump(spelled));
        assert_refused("shard#7", &decode(&["shard#7"], &value), &expected);
    }
    let plain = hexed(&[0; 30], false);
    let odd = &hexed(&record, false)[..9];
    for value in [plain.as_slice(), odd] {
        assert_refused(
            "shard#7",
            &decode(&["shard#7"], value),
            &length(value.len()),
        );
    }
}

/// The remedy of hexadecimal text stands for the lines that `xxd -p` writes by itself: 60 digits in each but the
/// last, and no more in the last. It rejects a hint that reads one line alone, and one that takes lines of other
/// widths.
#[test]
fn a_record_in_hexadecimal_lines_of_60_columns_keeps_the_remedy_of_one_line() {
    let record = shard_record().encode();
    let lines = |bytes: &[u8], widths: &[usize]| wrapped(&hexed(bytes, false), widths);
    let written = lines(&record, &[60, 60, 60, 60, 60, 60, 60, 60, 38]);
    let ended = [&written[..], b"\n"].concat();
    let emptied = [&ended[..], b"\n"].concat();
    let mut broken = written.clone();
    broken[61] = b'g';
    let remedy = undump("a shard record");
    let cases = [
        ("lines of 60", written, &remedy[..]),
        ("a last line feed", ended, &remedy),
        (
            "a last line of 60",
            lines(&record[..240], &[60; 8]),
            &remedy,
        ),
        ("an empty line behind the text", emptied, ""),
        (
            "a last line of 98",
            lines(&record, &[60, 60, 60, 60, 60, 60, 60, 98]),
            "",
        ),
        (
            "lines of 76",
            lines(&record, &[76, 76, 76, 76, 76, 76, 62]),
            "",
        ),
        (
            "lines of 58 behind the first",
            lines(&record, &[60, 58, 58, 58, 58, 58, 58, 58, 52]),
            "",
        ),
        ("a symbol outside the digits in the second line", broken, ""),
    ];
    for (case, value, hint) in cases {
        let refusal = format!(
            "kestrike-record: the {} bytes do not decode as the record of shard#7: Length\n{hint}",
            value.len()
        );
        assert_refused(case, &decode(&["shard#7"], &value), &refusal);
    }
}

#[test]
fn a_value_under_the_key_of_another_kind_exits_1_naming_the_kind_its_magic_opens() {
    let kinds = [
        (
            "shard#7",
            shard_record().encode(),
            "SHRD",
            "a shard record",
            "shard#<shard>",
        ),
        (
            "volume#vol-0a",
            volume_record().encode(),
            "VOLR",
            "a volume record",
            "volume#<volume id>",
        ),
        (
            "page#7#0",
            page().encode(),
            "PAGE",
            "a coverage page",
            "page#<shard>#<page>",
        ),
        (
            "standbys#3",
            census_value(),
            "STBY",
            "a standby census",
            "standbys#<zone>",
        ),
        (
            "replacement#7",
            receipt().encode(),
            "RPLC",
            "a replacement receipt",
            "replacement#<shard>",
        ),
    ];
    for (index, (_, value, magic, held, held_form)) in kinds.iter().enumerate() {
        let (key, _, _, name, form) = &kinds[(index + 1) % kinds.len()];
        let output = decode(&[key], value);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{key}: {stderr}");
        let lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(lines.len(), 3, "{key}: {stderr}");
        assert_eq!(
            lines[1],
            format!(
                "kestrike-record: cause: the value opens with {magic}, the magic of {held}, and the key names {name}"
            ),
            "{key}"
        );
        assert_eq!(
            lines[2],
            format!(
                "kestrike-record: remedy: give the key of the item the value was read from, of the form {held_form}, \
                 where {form} was given"
            ),
            "{key}"
        );
        assert!(output.stdout.is_empty(), "{key}: {}", text(&output.stdout));
    }
}

fn assert_usage(case: &str, output: &Output) {
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{case}: {stderr}");
    assert!(stderr.starts_with("kestrike-record: "), "{case}: {stderr}");
    assert!(stderr.contains(USAGE), "{case}: {stderr}");
    assert!(output.stdout.is_empty(), "{case}: {}", text(&output.stdout));
}

#[test]
fn each_usage_fault_exits_2_with_the_usage() {
    let record = shard_record().encode();
    let long = vec![0; ITEM_LIMIT + 1];
    let cases: [(&[&str], &[u8]); 11] = [
        (&[], &record),
        (&["shard#7", "shard#7"], &record),
        (&["--help", "shard#7"], &record),
        (&["bogus#7"], &record),
        (&["shard#07"], &record),
        (&["shard#0"], &record),
        (&["shard#"], &record),
        (&["page#7"], &record),
        (&["volume#vol-0A"], &record),
        (&["shard#7"], &[]),
        (&["shard#7"], &long),
    ];
    for (args, input) in cases {
        assert_usage(&format!("{args:?}"), &decode(args, input));
    }
    use std::os::unix::ffi::OsStrExt;
    let key = std::ffi::OsStr::from_bytes(b"shard#\xff\n\x1b[31m");
    let output = command(&[]).arg(key).stdin(Stdio::null()).output().unwrap();
    assert_usage("a key that is not UTF-8", &output);
    let stderr = text(&output.stderr);
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    for escaped in [r"\xFF", r"\n", r"\u{1b}"] {
        assert!(lines[0].contains(escaped), "{escaped} in {stderr}");
    }
    assert!(!output.stderr.contains(&0x1b), "{stderr}");
    assert!(lines[1].starts_with(USAGE), "{stderr}");
    let directory = File::open(env!("CARGO_MANIFEST_DIR")).unwrap();
    let output = command(&["shard#7"]).stdin(directory).output().unwrap();
    assert_usage("standard input that cannot be read", &output);
    assert!(text(&output.stderr).contains("reading standard input: "));
}

#[test]
fn a_failed_write_of_the_fields_exits_2_with_the_usage() {
    let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let (written, output) = fed(command(&["shard#7"]).stdout(full), &shard_record().encode());
    written.unwrap();
    assert_usage("standard output on a full device", &output);
    assert!(text(&output.stderr).contains("writing standard output: "));
}

/// `format-set` through the binary. The case stands in a module of its own, so the test inventory names it as
/// a case the target must hold.
mod format_set {
    use super::*;

    /// `kestrike-record format-set` prints the set the decoder's build declares, under the SHA-256 of the
    /// decoder's own file as the host's `sha256sum` gives it, and exits 0 with an empty environment and no
    /// standard input: it reads no key and no value, and the inspector's `format-compare` reads the set. A
    /// copy that may not read its own file prints no set and ends 2. A word behind `format-set` other than
    /// `--version` and `-V`, which answer the version, is a usage fault: status 2, no set, the line that
    /// says so and the usage, and status 2 also where that line cannot be written, on a device that takes
    /// no byte and at the process's file size limit. The word `build` is neither a word nor a key: status
    /// 2, the usage and no set, where a decoder that answered it with its set would print one.
    #[test]
    fn format_set_prints_the_decoder_s_own_digest_and_declared_set_and_takes_no_word_behind_it() {
        let record: &Path = env!("CARGO_BIN_EXE_kestrike-record").as_ref();
        let set = format_set_word::printed_set(record, "kestrike-record");
        format_set_word::read_by_format_compare(
            env!("CARGO_BIN_EXE_kestrike-inspect").as_ref(),
            &set,
        );
        format_set_word::an_unread_executable_prints_no_set(record, "kestrike-record");
        format_set_refusal::ends_2_where_standard_error_takes_no_byte(record);
        let behind = command(&["format-set", "shard#7"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_usage("a word behind format-set", &behind);
        let refusal = text(&behind.stderr);
        assert!(
            refusal.starts_with("kestrike-record: format-set takes no argument\n"),
            "{refusal}"
        );
        let unknown = command(&["build"]).stdin(Stdio::null()).output().unwrap();
        assert_usage("the word build", &unknown);
    }
}

#[test]
fn the_stored_volume_fixtures_and_empty_records_print_their_whole_output() {
    let volume = |format: u16, next: u32, pairs: &str, events: &str| {
        format!(
            "key: volume#vol-0b\nformat: {format}\nvolume: vol-0b\nstate: active\nsource: provisioned\n\
             lineage: none\nmodification: none\n\
             layout: units 2455207 slots 3 slot_units 818402 entries 33554432\nnext: {next}\nforced: true\n\
             fence: 12884901898 generation 3 epoch 10\nshard: none\n{pairs}{events}"
        )
    };
    let first =
        "pair: host 12 exhid e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1 key epoch 3 incarnation 7 attach 3\n";
    let second =
        "pair: host 13 exhid e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2 key epoch 4 incarnation 8 attach 5\n";
    let held = "event: seq 2 force host 9 era 2 instance none\n";
    let v2 = volume(
        2,
        4,
        &format!("pairs: 1\n{first}"),
        &format!("events: 2\n{held}event: seq 3 attach host 12 era 8 instance none\n"),
    );
    let stored = include_bytes!("../src/failover/fixtures/volume-v2.rec");
    assert_prints("volume#vol-0b", stored, &v2);
    let v3 = volume(
        3,
        9,
        &format!("pairs: 2\n{first}{second}"),
        &format!(
            "events: 5\n{held}event: seq 3 attach host 12 era 8 instance i-0000000c\n\
             event: seq 5 ended host 13 era 2 instance i-0000000000000000d\n\
             event: seq 7 gone host 14 era 2 instance i-0000000e\n\
             event: seq 8 attach host 15 era 2 instance none\n"
        ),
    );
    let stored = include_bytes!("../src/failover/fixtures/volume-v3.rec");
    assert_prints("volume#vol-0b", stored, &v3);
    let v5 = v3
        .replacen("format: 3", "format: 5", 1)
        .replacen("shard: none", "shard: 7", 1)
        .replacen(
            "attach 3\n",
            "attach 3 limits slots 64 payload_units 4096 reserve_units 1 chunk_len 65536 encoding sealed \
             largest_units 17 admitted true\n",
            1,
        );
    let stored = include_bytes!("../src/failover/fixtures/volume-v5.rec");
    assert_prints("volume#vol-0b", stored, &v5);
    let empty = CoveragePage {
        fence: 0,
        saturated: false,
        entries: Vec::new(),
        ..CoveragePage::default()
    };
    let page_lines = "key: page#7#1\nformat: 2\nfence: 0\nsaturated: false\nentries: 0 bytes\n";
    assert_prints("page#7#1", &empty.encode(), page_lines);
    let mut census = b"STBY".to_vec();
    for half in [1u16, 3, 0] {
        census.extend(half.to_be_bytes());
    }
    let census_lines = "key: standbys#3\nformat: 1\nzone: 3\nslots: 0\n";
    assert_prints("standbys#3", &census, census_lines);
}

/// A page's fence prints its number and, behind it, the quotient and the remainder of the number by 2^32, the
/// generation and the epoch that a reader of the line otherwise divides out by hand; a fence of zero prints alone.
/// Each expected line is worked by hand: 4 * 4294967296 is 17179869184, and 2^64 - 1 is 4294967295 * 4294967296
/// + 4294967295. A split at another bit than the thirty-second, or one that drops a remainder of zero, fails here.
#[test]
fn a_page_s_fence_prints_its_generation_and_its_epoch_behind_its_number() {
    for (fence, shown) in [
        (0, "0"),
        (4_294_967_295, "4294967295 generation 0 epoch 4294967295"),
        (4_294_967_296, "4294967296 generation 1 epoch 0"),
        (12_884_901_896, "12884901896 generation 3 epoch 8"),
        (17_179_869_184, "17179869184 generation 4 epoch 0"),
        (
            u64::MAX,
            "18446744073709551615 generation 4294967295 epoch 4294967295",
        ),
    ] {
        let page = CoveragePage {
            fence,
            saturated: false,
            entries: Vec::new(),
            ..CoveragePage::default()
        };
        let lines = format!(
            "key: page#7#0\nformat: 2\nfence: {shown}\nsaturated: false\nentries: 0 bytes\n"
        );
        assert_prints("page#7#0", &page.encode(), &lines);
    }
}

#[path = "support/version.rs"]
#[allow(
    dead_code,
    reason = "this target expects the lines of its own binary's formats alone"
)]
mod version;

fn takes(sample: &Written) -> bool {
    let output = decode(&[sample.key], &sample.value);
    let stderr = text(&output.stderr);
    match output.status.code() {
        Some(0) => true,
        Some(1) if stderr.contains("do not decode as the record of") => false,
        other => panic!("{}: exit {other:?}: {stderr}", sample.key),
    }
}

#[test]
fn the_decoder_takes_the_written_versions_that_lie_inside_the_read_range_version_prints() {
    use kestrike::failover::rollout::Family;
    let printed = text(&decode(&["--version"], b"").stdout);
    let mut written = Vec::new();
    for line in printed.lines().skip(1) {
        let (family, (low, high)) =
            version::read_range(line).unwrap_or_else(|| panic!("{line} names no read range"));
        let samples = written::written(family).unwrap_or_else(|| panic!("{line} has no samples"));
        let versions: Vec<u32> = samples.iter().map(|sample| sample.version).collect();
        let taken: Vec<u32> = (samples.iter().filter(|sample| takes(sample)))
            .map(|sample| sample.version)
            .collect();
        let ranged: Vec<u32> = (versions.iter().copied())
            .filter(|version| (low..=high).contains(version))
            .collect();
        assert_eq!(
            taken, ranged,
            "{line}: of the written versions {versions:?} the decoder takes the first list and the printed \
             range holds the second"
        );
        written.push((family, versions));
    }
    assert_eq!(
        written,
        [
            (Family::ShardRecord, vec![2, 3, 4, 5, 6, 7]),
            (Family::VolumeRecord, vec![2, 3, 4, 5]),
            (Family::CoveragePage, vec![2]),
            (Family::Census, vec![1]),
            (Family::Receipt, vec![1, 3]),
            (Family::AttachmentEra, vec![1, 2, 3, u32::MAX]),
        ]
    );
}

#[test]
fn version_answers_with_the_build_s_revision_and_the_record_formats_ahead_of_the_key() {
    use kestrike::failover::rollout::Family;
    let formats = [
        version::reads(Family::ShardRecord),
        version::reads(Family::VolumeRecord),
        version::reads(Family::CoveragePage),
        version::reads(Family::Census),
        version::reads(Family::Receipt),
        version::reads(Family::AttachmentEra),
    ];
    let record = shard_record().encode();
    for words in [
        &["--version"][..],
        &["-V"],
        &["shard#7", "--version"],
        &["-V", "shard#7"],
        &["--help", "--version"],
        &["bogus#7", "shard#7", "-V"],
        &["format-set", "--version"],
        &["format-set", "-V"],
    ] {
        let output = decode(words, &record);
        version::assert_answer("kestrike-record", &formats, &output, &words);
    }
    for word in ["version", "--Version", "-v"] {
        assert_usage(word, &decode(&[word], &record));
    }
}

#[test]
fn help_prints_the_help_text_and_exits_0() {
    for flag in ["--help", "-h"] {
        let output = decode(&[flag], &[]);
        assert_eq!(output.status.code(), Some(0), "{flag}");
        assert!(output.stderr.is_empty(), "{flag}: {}", text(&output.stderr));
        assert_eq!(text(&output.stdout), HELP, "{flag}");
    }
}

const HELP: &str = include_str!("../help/kestrike-record.txt");

fn line_names(printed: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in printed.lines().skip(2) {
        let name = line.split_once(':').map_or(line, |(name, _)| name);
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

fn help_names(kind: &str) -> Vec<String> {
    let opening = format!("- {kind}: ");
    let at = HELP
        .find(&opening)
        .unwrap_or_else(|| panic!("the help holds no bullet {opening:?}"));
    let bullet = HELP[at + 2..].split("\n- ").next().unwrap();
    let bullet = bullet.split("\n\n").next().unwrap();
    bullet
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_help_lists_each_kind_s_lines_in_the_order_the_decoder_prints_them() {
    let cases = [
        ("a shard record", "shard#7", standby_record().encode()),
        ("a volume record", "volume#vol-0a", volume_record().encode()),
        ("a coverage page", "page#7#1", page().encode()),
        ("a census", "standbys#3", census_value()),
        ("a replacement receipt", "replacement#7", receipt().encode()),
    ];
    for (kind, key, value) in cases {
        let output = decode(&[key], &value);
        assert_eq!(output.status.code(), Some(0), "{key}");
        assert_eq!(
            help_names(kind),
            line_names(&text(&output.stdout)),
            "{kind}"
        );
    }
    assert!(HELP.contains(&format!(" {ITEM_LIMIT} bytes")), "{HELP}");
}

fn assert_once(printed: &str, wanted: &str) {
    let name = &wanted[..=wanted.find(':').unwrap()];
    let held: Vec<&str> = printed
        .lines()
        .filter(|line| line.starts_with(name))
        .collect();
    assert_eq!(held, [wanted], "{printed}");
}

#[test]
fn each_single_reach_prints_its_word_beside_each_label_state() {
    let cases = [
        (Reach::Instance, 1, "reach: instance", "pending"),
        (Reach::Instance, 2, "reach: instance", "committed"),
        (Reach::Attached, 1, "reach: attached", "pending"),
        (Reach::Attached, 2, "reach: attached", "committed"),
    ];
    for (reach, state, reach_line, word) in cases {
        let record = ShardRecord {
            spare: None,
            reach,
            ..shard_record()
        };
        let output = decode(&["shard#7"], &labelled(&record, state));
        assert_eq!(
            output.status.code(),
            Some(0),
            "{word}: {}",
            text(&output.stderr)
        );
        let printed = text(&output.stdout);
        let label_line = format!("label: {word} format 112233445566778899aabbccddeef001");
        assert_once(&printed, reach_line);
        assert_once(&printed, &label_line);
    }
}

#[test]
fn a_volume_record_of_format_2_prints_its_format_and_no_shard() {
    let record = VolumeRecord {
        pairs: Vec::new(),
        events: Vec::new(),
        shard: None,
        ..volume_record()
    };
    let output = decode(&["volume#vol-0a"], &record.encode());
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let printed = text(&output.stdout);
    for wanted in ["format: 2", "shard: none", "pairs: 0", "events: 0"] {
        assert_once(&printed, wanted);
    }
    let listed = |line: &str| line.starts_with("pair: ") || line.starts_with("event: ");
    assert!(!printed.lines().any(listed), "{printed}");
}

#[test]
fn a_read_only_standard_output_exits_2_with_the_usage() {
    let record = shard_record().encode();
    for (args, input) in [(&["shard#7"][..], &record[..]), (&["--help"][..], &[][..])] {
        let read_only = File::open("/dev/null").unwrap();
        let (_, output) = fed(command(args).stdout(read_only), input);
        assert_usage(&format!("{args:?} to a read-only output"), &output);
        assert!(text(&output.stderr).contains("writing standard output: "));
    }
}

/// [`scratch`] creates the test directory; `Scratch` removes it on drop. This `Scratch` stays apart from the tools
/// crate's checked helper: the tools crate builds that helper for its own tests alone, so this crate's test target
/// defines its own guard.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

fn scratch(name: &str) -> Scratch {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    let base = scratch::temp_base(owner);
    Scratch(scratch::own_dir(
        &base,
        &format!("kestrike-record-cli-{name}"),
        0o700,
    ))
}

#[test]
fn a_write_past_the_file_size_limit_exits_2_and_a_capped_standard_error_keeps_each_status() {
    let dir = scratch("capped");
    let record = shard_record().encode();
    let fields = decode(&["shard#7"], &record).stdout;
    for (name, args, input, printed, limit) in [
        ("fields", &["shard#7"][..], &record[..], &fields[..], 0),
        ("help", &["--help"][..], &[][..], HELP.as_bytes(), 0),
        (
            "fields-short",
            &["shard#7"][..],
            &record[..],
            &fields[..],
            8,
        ),
        ("help-short", &["--help"][..], &[][..], HELP.as_bytes(), 8),
    ] {
        let path = dir.join(name);
        let out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let (_, output) = fed(capped(command(args).stdout(out), limit), input);
        assert_usage(&format!("{args:?} past the file size limit"), &output);
        assert!(text(&output.stderr).contains("writing standard output: "));
        let kept = usize::try_from(limit).unwrap();
        assert!(printed.len() > kept, "{name}");
        assert_eq!(fs::read(&path).unwrap(), printed[..kept], "{name}");
    }
    let cut = &record[..record.len() - 1];
    for (name, args, input, status) in [
        ("usage", &[][..], &record[..], 2),
        ("named", &["shard#8"][..], &record[..], 1),
        ("refused", &["shard#7"][..], cut, 1),
    ] {
        let path = dir.join(name);
        let errors = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let (_, output) = fed(capped(command(args).stderr(errors), 0), input);
        assert_eq!(output.status.code(), Some(status), "{name}");
        assert!(output.stdout.is_empty(), "{name}");
        assert_eq!(fs::metadata(&path).unwrap().len(), 0, "{name}");
    }
}

/// The help's example with its indent of two spaces removed: the whole indented block that holds the line closing
/// the example's subshell, from the first line below the paragraph above the block to the last line above the
/// paragraph below it. A command that the help places ahead of the subshell or behind it is part of the text the
/// cases run and of the text README's block is compared with.
fn example_text() -> String {
    let lines: Vec<&str> = HELP.lines().collect();
    let indented = |line: &&str| line.is_empty() || line.starts_with("  ");
    let close = lines.iter().position(|line| *line == "  )").unwrap();
    let first = lines[..close]
        .iter()
        .rposition(|line| !indented(line))
        .unwrap()
        + 1;
    let last = lines[close..]
        .iter()
        .position(|line| !indented(line))
        .unwrap()
        + close;
    lines[first..last]
        .iter()
        .map(|line| line.strip_prefix("  ").unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
        .trim_matches('\n')
        .to_owned()
}

fn example() -> String {
    example_text()
        .replace("<profile>", "read")
        .replace("<region>", "r")
        .replace("<table>", "t")
}

fn place_request() -> String {
    [
        "dynamodb",
        "describe-table",
        "--profile",
        "read",
        "--region",
        "r",
        "--table-name",
        "t",
        "--query",
        "Table.[TableName, TableId]",
        "--output",
        "text",
    ]
    .iter()
    .map(|arg| format!("arg {arg}\n"))
    .collect()
}

fn request(pk: &str) -> String {
    let key = format!("{{\"pk\":{{\"S\":\"{pk}\"}}}}");
    let item: String = [
        "dynamodb",
        "get-item",
        "--profile",
        "read",
        "--region",
        "r",
        "--table-name",
        "t",
        "--consistent-read",
        "--return-consumed-capacity",
        "TOTAL",
        "--key",
        &key,
        "--query",
        "[ConsumedCapacity.TableName, Item.pk.S, Item.ver.N, Item.val.B, Item.wid.B]",
        "--output",
        "text",
    ]
    .iter()
    .map(|arg| format!("arg {arg}\n"))
    .collect();
    place_request() + &item
}

const WID: &str = "\\tAAAAAAAAAAAAAAAAAAAAAA==";

const STORE: &str = "table: t\nregion: r\ninstance: 07070707-0707-0707-0707-070707070707\n";

const PLACE: &str = "printf 't\\t07070707-0707-0707-0707-070707070707\\n'";

const VALID: &str = "printf 't\\tshard#7\\t5\\t'; base64 -w0 < \"$RECORD\"; printf '\\tAAAAAAAAAAAAAAAAAAAAAA==\\n'";

/// The stand-in `aws` uses this reply when the requested key is absent from `t`.
const ABSENT: &str = "printf 't\\tNone\\tNone\\tNone\\tNone\\n'";

/// The stand-in `aws` uses this reply for an item at version `ver`.
fn versioned(ver: &str) -> String {
    format!("printf 't\\tshard#7\\t{ver}\\t'; base64 -w0 < \"$RECORD\"; printf '{WID}\\n'")
}

const STAND_IN: &str = "#!/bin/bash\nprintf 'arg %s\\n' \"$@\" >&2\n\
     [ \"$AWS_IGNORE_CONFIGURED_ENDPOINT_URLS\" = true ] || exit 99\n\
     [ \"$LC_ALL\" = C ] || exit 96\n\
     case $2 in describe-table) eval \"$PLACE_TEXT\";; *) eval \"$REPLY_TEXT\";; esac\n";

/// The writer child alone holds `bin/<name>` open for writing and exits before `stand_in` returns.
fn stand_in(dir: &Path, name: &str, script: &str) {
    child_writer::written_by_a_child(&dir.join("bin").join(name), script, Command::output);
}

fn example_dir(name: &str) -> Scratch {
    let dir = scratch(name);
    fs::write(dir.join("record"), shard_record().encode()).unwrap();
    fs::create_dir(dir.join("tmp")).unwrap();
    fs::create_dir(dir.join("bin")).unwrap();
    stand_in(&dir, "aws", STAND_IN);
    dir
}

/// Runs `body` under bash with `entered` as the bytes of its standard input, behind `prefix` and shell definitions
/// that shadow `aws`. The stand-in `aws` of `dir` writes each argument it is given to standard error and prints
/// what `reply` evaluates to. A write of `entered` that fails with `BrokenPipe` is a block that exited ahead of
/// its read and closed its standard input, and the output returned tells that outcome.
fn run_script(dir: &Path, prefix: &str, body: &str, entered: &[u8], reply: &str) -> Output {
    let shadows = "aws() { echo shadowed >&2; exit 98; }\nalias aws='echo aliased >&2; false'";
    let decoder = "kestrike-record() { echo decode >> \"$TRACE\"; \"$DECODER\" \"$@\"; }";
    let script = format!("set -C\nshopt -s expand_aliases\n{prefix}\n{shadows}\n{decoder}\n{body}");
    let mut child = Command::new("bash")
        .arg("-c")
        .arg(script)
        .env_clear()
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", dir.join("bin").display()),
        )
        .env("LANG", "en_US.UTF-8")
        .env("DECODER", env!("CARGO_BIN_EXE_kestrike-record"))
        .env("RECORD", dir.join("record"))
        .env("REPLY_TEXT", reply)
        .env("PLACE_TEXT", PLACE)
        .env("TRACE", dir.join("trace"))
        .env("TMPDIR", dir.join("tmp"))
        .env("AWS_ENDPOINT_URL_DYNAMODB", "http://127.0.0.1:9")
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    match input.write_all(entered) {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => {}
        written => written.unwrap(),
    }
    drop(input);
    child.wait_with_output().unwrap()
}

/// Runs the help's example by [`run_script`].
fn run_entered(dir: &Path, prefix: &str, entered: &[u8], reply: &str) -> Output {
    run_script(dir, prefix, &example(), entered, reply)
}

fn run_example(dir: &Path, prefix: &str, pk: &str, reply: &str) -> Output {
    run_entered(dir, prefix, format!("{pk}\n").as_bytes(), reply)
}

/// The arguments the stand-in `aws` wrote to `stderr`, one `arg` line each.
fn asked(stderr: &str) -> String {
    stderr
        .lines()
        .filter(|line| line.starts_with("arg "))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// The decoder writes this line to `stderr` when it rejects `pk` as a store record key.
fn no_key(pk: &str) -> String {
    format!("kestrike-record: {pk:?} is no key of a store record")
}

/// The count of decoder runs the example traced in `dir`. The trace is removed behind the count.
fn decodes(dir: &Path) -> usize {
    let traced = fs::read_to_string(dir.join("trace")).unwrap_or_default();
    let _ = fs::remove_file(dir.join("trace"));
    traced.lines().filter(|line| *line == "decode").count()
}

#[test]
fn the_help_s_example_decodes_a_reply_and_stops_on_each_unread_one() {
    let dir = example_dir("example");
    let record = shard_record().encode();
    let fields = text(&decode(&["shard#7"], &record).stdout);
    let decoded = |ver: &str| format!("ver: {ver}\n{fields}");
    let keyed = "printf 't\\tshard#7";
    let wid = |wid: &str| format!("{keyed}\\t5\\t'; base64 -w0 < \"$RECORD\"; printf '{wid}\\n'");
    let unreadable = |reply: &str| {
        (
            "",
            "shard#7",
            reply.to_owned(),
            2,
            "item unreadable\n".to_owned(),
        )
    };
    let b64 = text(
        &Command::new("base64")
            .arg("-w0")
            .arg(dir.join("record"))
            .output()
            .unwrap()
            .stdout,
    );
    let late = "base64() { command base64 \"$@\" || return; \
                [ ! -e \"$TRACE.b64\" ] || return 1; : > \"$TRACE.b64\"; }";
    // `bin/ended` forwards the `x` probe to `$REAL`. For payloads, it kills itself with `SIGKILL` when `$END` is
    // `signal`; otherwise it exits with status 2.
    let ended = "#!/bin/bash\nvalue=$(base64 -w0)\n\
                 [ \"$value\" != eA== ] || { printf x | \"$REAL\" \"$@\"; exit; }\n\
                 echo 'shard: 7'\n[ \"$END\" != signal ] || kill -KILL $$\nexit 2\n";
    stand_in(&dir, "ended", ended);
    let top = "18446744073709551615";
    let nineteen = "1000000000000000000";
    let mut cases = vec![
        ("", "shard#7", VALID.to_owned(), 0, decoded("5")),
        ("set -e", "shard#7", VALID.to_owned(), 0, decoded("5")),
        ("", "shard#7", versioned(top), 0, decoded(top)),
        ("", "shard#7", versioned(nineteen), 0, decoded(nineteen)),
        (
            "",
            "shard#7",
            wid("\\t/////////////////////w=="),
            0,
            decoded("5"),
        ),
        (
            "",
            "shard#7",
            format!("{keyed}\\t5\\tAAAA{WID}\\n'"),
            1,
            "ver: 5\nval: AAAA\n".to_owned(),
        ),
        (
            "",
            "shard#7",
            ABSENT.to_owned(),
            2,
            "no item: shard#7\n".to_owned(),
        ),
        (
            "",
            "replacement#7",
            ABSENT.to_owned(),
            2,
            "no item: replacement#7\n".to_owned(),
        ),
        (
            "",
            "shard#07",
            ABSENT.to_owned(),
            2,
            "key refused\n".to_owned(),
        ),
        (
            "",
            "replacement#07",
            ABSENT.to_owned(),
            2,
            "key refused\n".to_owned(),
        ),
        ("", "-h", ABSENT.to_owned(), 2, "key refused\n".to_owned()),
        (
            "",
            "shard#7'$(echo pasted >&2)'",
            ABSENT.to_owned(),
            2,
            "key refused\n".to_owned(),
        ),
        (
            late,
            "shard#7",
            VALID.to_owned(),
            1,
            format!("ver: 5\nval: {b64}\n"),
        ),
        (
            "export REAL=$DECODER END=exit; DECODER=$PWD/bin/ended",
            "shard#7",
            VALID.to_owned(),
            2,
            format!("ver: 5\nval: {b64}\n"),
        ),
        (
            "export REAL=$DECODER END=signal; DECODER=$PWD/bin/ended",
            "shard#7",
            VALID.to_owned(),
            137,
            format!("ver: 5\nval: {b64}\n"),
        ),
        (
            "set -r",
            "shard#7",
            VALID.to_owned(),
            2,
            "no decoder\n".to_owned(),
        ),
        (
            "DECODER=/nonexistent",
            "shard#7",
            VALID.to_owned(),
            2,
            "no decoder\n".to_owned(),
        ),
        (
            "",
            "shard#7",
            "echo denied >&2; exit 254".to_owned(),
            2,
            "read failed\n".to_owned(),
        ),
        (
            "",
            "shard#7",
            format!("{VALID}; exit 254"),
            2,
            "read failed\n".to_owned(),
        ),
        (
            "TMPDIR=$TMPDIR/absent",
            "shard#7",
            VALID.to_owned(),
            0,
            decoded("5"),
        ),
    ];
    for reply in [
        format!("{VALID}; echo"),
        format!("{VALID}; echo 5"),
        format!("{keyed}\\t5\\t\\t'; base64 -w0 < \"$RECORD\"; printf '{WID}\\n'"),
        format!("{keyed}\\t\\t5\\t'; base64 -w0 < \"$RECORD\"; printf '{WID}\\n'"),
        format!("{keyed}\\t5\\t'; base64 -w0 < \"$RECORD\"; printf '{WID}'"),
        format!("{keyed}\\t5\\t'; base64 -w0 < \"$RECORD\"; printf '!!{WID}\\n'"),
        format!("{keyed}\\t5\\tA'; base64 -w0 < \"$RECORD\"; printf '{WID}\\n'"),
        format!("{keyed}\\t5\\t{WID}\\n'"),
        format!("{keyed}\\t5\\tNone{WID}\\n'"),
        format!("{keyed}\\t0\\tAAAA{WID}\\n'"),
        format!("{keyed}\\t05\\tAAAA{WID}\\n'"),
        format!("{keyed}\\t18446744073709551616\\tAAAA{WID}\\n'"),
        format!("{keyed}\\t100000000000000000000\\tAAAA{WID}\\n'"),
        format!("{keyed}\\t5\\t!!!!{WID}\\n'"),
        format!("{keyed}\\tNone\\tAAAA{WID}\\n'"),
        format!("{keyed}\\tNone\\tNone\\tNone\\n'"),
        format!("{keyed}\\tNone\\tNone\\n'"),
        format!("{keyed}\\tNone\\tNone\\tNone\\tNone\\n'"),
        format!("{keyed}\\n'"),
        "printf 't\\tNone\\tNone\\tNone\\n'".to_owned(),
        "printf 't\\tNone\\tNone\\tNone\\tNone\\tNone\\n'".to_owned(),
        VALID.replacen("shard#7", "shard#9", 1),
        VALID.replacen("shard#7", "shard#77", 1),
        VALID.replacen("shard#7", "shard#", 1),
        VALID.replacen("shard#7", "None", 1),
        VALID.replacen("shard#7\\t", "", 1),
        format!("{keyed}\\tx5\\tAAAA{WID}\\n'"),
        format!("{keyed}\\t\u{661}\u{662}\\tAAAA{WID}\\n'"),
        format!("{keyed}\\t5\\t'; base64 -w0 < \"$RECORD\"; echo"),
        wid("\\tNone"),
        wid("\\t"),
        wid("\\tAAAAAAAAAAAAAAAAAAAA"),
        wid("\\tAAAAAAAAAAAAAAAAAAAAAAA="),
        wid("\\tAAAAAAAAAAAAAAAAAAAAAB=="),
        wid("\\tAAAAAAAAAAAAAAAAAAAAA=="),
    ] {
        cases.push(unreadable(&reply));
    }
    // The reader requires an exact `t` first field followed by item fields.
    for reply in [
        "printf 'None\\tNone\\tNone\\tNone\\tNone\\n'".to_owned(),
        "echo None".to_owned(),
        "true".to_owned(),
        VALID.replacen("t\\t", "None\\t", 1),
        VALID.replacen("t\\t", "u\\t", 1),
        VALID.replacen("t\\t", "tt\\t", 1),
        "echo t".to_owned(),
    ] {
        cases.push(unreadable(&reply));
    }
    cases.push((
        "shopt -s nocasematch",
        "shard#7",
        wid("\\tAAAAAAAAAAAAAAAAAAAAAa=="),
        2,
        "item unreadable\n".to_owned(),
    ));
    // The version of this reply stands in Arabic-Indic digits, which the example's pattern reads as a version
    // under the locale that `run_script` sets and refuses under C. Behind a name reference or an attribute that
    // the shell holds under `LC_ALL`, the example's checks of the reply still run under C.
    for prefix in ["declare -n LC_ALL=other", "declare -l LC_ALL"] {
        cases.push((
            prefix,
            "shard#7",
            format!("{keyed}\\t\u{661}\u{662}\\tAAAA{WID}\\n'"),
            2,
            "item unreadable\n".to_owned(),
        ));
    }
    for (prefix, pk, reply, status, outcome) in cases {
        let output = run_example(&dir, prefix, pk, &reply);
        let case = format!("{prefix} {pk} {reply}");
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{case}: {stderr}");
        let unasked = matches!(outcome.as_str(), "key refused\n" | "no decoder\n");
        let payload_runs = usize::from(outcome.starts_with("ver: "));
        let (printed, read) = match unasked {
            true => (outcome, String::new()),
            false => (format!("pk: {pk}\n{STORE}{outcome}"), request(pk)),
        };
        assert_eq!(text(&output.stdout), printed, "{case}");
        assert!(
            !stderr.lines().any(|line| line == "pasted"),
            "{case}: {stderr}"
        );
        assert_eq!(asked(&stderr), read, "{case}");
        if unasked {
            let lines: Vec<&str> = stderr.lines().collect();
            let [line] = lines[..] else {
                panic!("{case}: {stderr}");
            };
            let (said, whole) = match (prefix, pk) {
                ("set -r", _) => ("restricted: cannot redirect output".to_owned(), false),
                ("DECODER=/nonexistent", _) => {
                    ("/nonexistent: No such file or directory".to_owned(), false)
                }
                (_, "-h") => (HELP.lines().next().unwrap().to_owned(), true),
                _ => (no_key(pk), true),
            };
            assert!(line.ends_with(&said), "{case}: {stderr}");
            assert!(!whole || line == said, "{case}: {stderr}");
        }
        let _ = fs::remove_file(dir.join("trace.b64"));
        let probes = usize::from(prefix != "set -r");
        assert_eq!(decodes(&dir), probes + payload_runs, "{case}");
        let left = fs::read_dir(dir.join("tmp")).unwrap().count();
        assert_eq!(left, 0, "{case}");
    }
}

/// The store is asked for the key the example read from its own standard input, whatever value, attribute or name
/// reference the shell holds under the example's names. No request is made where the key line did not read whole,
/// where a name of the example is read-only, or where the decoder refuses the key as entered. Each case names the
/// count of decoder runs: 2 for a decoded reply, 1 for a key the decoder's check refused and 0 for a key that was
/// not read. Each reply carries the version `u64::MAX`, which bash holds as -1 in a variable with the integer
/// attribute, so a decoded reply shows that the example's `ver` carries none.
#[test]
fn the_help_s_example_asks_the_store_for_the_key_entered_and_for_none_it_did_not_read() {
    let dir = example_dir("entered");
    let fields = text(&decode(&["shard#7"], &shard_record().encode()).stdout);
    let ver = "18446744073709551615";
    let decoded = format!("pk: shard#7\n{STORE}ver: {ver}\n{fields}");
    let aliased = "declare -n pk=other; readonly other='shard#9'";
    for (prefix, entered, runs) in [
        ("readonly pk='shard#9'", "shard#7\n", 0),
        ("pk='shard#9'", "shard#7", 0),
        ("pk='shard#9'", "", 0),
        ("readonly val=AAAA", "shard#7\n", 0),
        ("readonly LC_ALL=en_US.UTF-8", "shard#7\n", 0),
        ("declare -rn pk=other", "shard#7\n", 0),
        ("declare -l pk", "volume#vol-0A\n", 1),
        ("pk='shard#9'", "shard#7\n", 2),
        ("declare -l pk", "shard#7\n", 2),
        ("declare -u pk", "shard#7\n", 2),
        ("declare -i pk=9", "shard#7\n", 2),
        ("declare -n pk=expected", "shard#7\n", 2),
        ("declare -n expected=pk", "shard#7\n", 2),
        (aliased, "shard#7\n", 2),
        ("pk=('shard#9' 'shard#8')", "shard#7\n", 2),
        ("declare -u val; declare -i ver=9", "shard#7\n", 2),
        ("declare -u table; declare -i region", "shard#7\n", 2),
        ("readonly table=x", "shard#7\n", 0),
        ("readonly region=x", "shard#7\n", 0),
        ("readonly profile=x", "shard#7\n", 0),
        ("readonly place=x", "shard#7\n", 0),
        ("declare -i profile; declare -u place", "shard#7\n", 2),
        ("", "shard#7\nshard#9\n", 2),
    ] {
        let output = run_entered(&dir, prefix, entered.as_bytes(), &versioned(ver));
        let case = format!("{prefix} {entered:?}");
        let stderr = text(&output.stderr);
        let (status, printed, read) = match runs {
            2 => (0, decoded.as_str(), request("shard#7")),
            _ => (2, "key refused\n", String::new()),
        };
        assert_eq!(output.status.code(), Some(status), "{case}: {stderr}");
        assert_eq!(text(&output.stdout), printed, "{case}");
        assert_eq!(asked(&stderr), read, "{case}");
        assert_eq!(decodes(&dir), runs, "{case}");
        let refusals: Vec<&str> = (stderr.lines())
            .filter(|line| line.starts_with("kestrike-record: "))
            .collect();
        let said = [no_key(entered.trim_end_matches('\n'))];
        let wanted: &[String] = if runs == 1 { &said } else { &[] };
        assert_eq!(refusals, wanted, "{case}");
    }
}

#[test]
fn the_help_s_example_reads_a_further_key_by_its_name() {
    let dir = example_dir("further");
    let fields = text(&decode(&["shard#7"], &shard_record().encode()).stdout);
    let decoded = format!("pk: shard#7\n{STORE}ver: 5\n{fields}");
    let body = format!("{}\nstore_read", example());
    for (first, printed, asks) in [
        ("shard#7", decoded.as_str(), 2),
        ("shard#07", "key refused\n", 1),
    ] {
        let entered = format!("{first}\nshard#7\nshard#9\n");
        let output = run_script(&dir, "", &body, entered.as_bytes(), VALID);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{first}: {stderr}");
        assert_eq!(
            text(&output.stdout),
            format!("{printed}{decoded}"),
            "{first}"
        );
        assert_eq!(asked(&stderr), request("shard#7").repeat(asks), "{first}");
    }
}

/// An operator who replaces each of the operator file's three names where it first stands has replaced it
/// everywhere: the example then asks the store under those values and decodes the reply. An example that names
/// the table in its request and once more in its check of the reply prints `item unreadable` for this reply,
/// the word of a reply that is not the table's.
#[test]
fn the_help_s_example_decodes_with_each_operator_value_replaced_in_one_place() {
    let dir = example_dir("once");
    let fields = text(&decode(&["shard#7"], &shard_record().encode()).stdout);
    let once = example_text()
        .replacen("<profile>", "read", 1)
        .replacen("<region>", "r", 1)
        .replacen("<table>", "t", 1);
    let output = run_script(&dir, "", &once, b"shard#7\n", VALID);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(
        text(&output.stdout),
        format!("pk: shard#7\n{STORE}ver: 5\n{fields}")
    );
    assert_eq!(asked(&stderr), request("shard#7"));
}

#[test]
fn the_help_s_example_asks_nothing_under_an_empty_value_and_passes_each_value_as_one_argument() {
    let dir = example_dir("values");
    let instance = STORE.lines().nth(2).unwrap();
    let failed = format!("{instance}\nread failed");
    for (profile, region, table, outcome, asks) in [
        ("read", "", "t", "read failed", 0),
        ("read", "r", "", "read failed", 0),
        ("", "r", "t", "read failed", 0),
        ("read", "r", "t u", "place unreadable", 1),
        ("read", "r s", "t", failed.as_str(), 2),
        ("read me", "r", "t", failed.as_str(), 2),
    ] {
        let script = example_text()
            .replace("<profile>", profile)
            .replace("<region>", region)
            .replace("<table>", table);
        let output = run_script(&dir, "", &script, b"shard#7\n", "exit 255");
        let case = format!("{profile:?} {region:?} {table:?}");
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case}: {stderr}");
        assert_eq!(
            text(&output.stdout),
            format!("pk: shard#7\ntable: {table}\nregion: {region}\n{outcome}\n"),
            "{case}"
        );
        let named = |trace: String| {
            trace
                .replace("arg read\n", &format!("arg {profile}\n"))
                .replace("arg r\n", &format!("arg {region}\n"))
                .replace("arg t\n", &format!("arg {table}\n"))
        };
        let read = match asks {
            0 => String::new(),
            1 => named(place_request()),
            _ => named(request("shard#7")),
        };
        assert_eq!(asked(&stderr), read, "{case}");
        assert_eq!(decodes(&dir), 1, "{case}");
    }
}

#[test]
fn the_help_s_example_prints_the_table_s_id_ahead_of_the_item_and_asks_for_no_item_without_it() {
    let dir = example_dir("place");
    let fields = text(&decode(&["shard#7"], &shard_record().encode()).stdout);
    let other = "5d4c3b2a-1f0e-4d9c-8b7a-6f5e4d3c2b1a";
    let place = |reply: &str| format!("PLACE_TEXT=\"{reply}\"");
    let placed =
        |tail: &str| format!("pk: shard#7\ntable: t\nregion: r\ninstance: {other}\n{tail}");
    let unplaced = "pk: shard#7\ntable: t\nregion: r\nplace unreadable\n";
    let mut cases = vec![
        (
            String::new(),
            VALID,
            0,
            format!("pk: shard#7\n{STORE}ver: 5\n{fields}"),
        ),
        (
            place(&format!("printf 't\\\\t{other}\\\\n'")),
            ABSENT,
            2,
            placed("no item: shard#7\n"),
        ),
        (
            place(&format!("printf 't\\\\t{}\\\\n'", other.to_uppercase())),
            VALID,
            0,
            placed(&format!("ver: 5\n{fields}")),
        ),
    ];
    for reply in [
        "echo denied >&2; exit 254".to_owned(),
        format!("printf 't\\\\t{other}\\\\n'; exit 254"),
        "echo None".to_owned(),
        "true".to_owned(),
        "printf 't\\\\tNone\\\\n'".to_owned(),
        format!("printf 'u\\\\t{other}\\\\n'"),
        format!("printf 't\\\\t{other}'"),
        format!("printf 't\\\\t{other}\\\\n\\\\n'"),
        format!("printf 't\\\\t{}\\\\n'", &other[..35]),
        format!("printf 't\\\\t{other}\\\\tx\\\\n'"),
        format!("printf 't\\\\t{}\\\\n'", other.replace('-', "")),
    ] {
        cases.push((place(&reply), VALID, 2, unplaced.to_owned()));
    }
    for (prefix, reply, status, printed) in cases {
        let output = run_example(&dir, &prefix, "shard#7", reply);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{prefix}: {stderr}");
        let read = match printed == unplaced {
            true => place_request(),
            false => request("shard#7"),
        };
        assert_eq!(text(&output.stdout), printed, "{prefix}");
        assert_eq!(asked(&stderr), read, "{prefix}");
        assert_eq!(decodes(&dir), 1 + usize::from(status == 0), "{prefix}");
    }
}

fn store_read_section(readme: &str) -> &str {
    let mut sections = readme.split("\n### Reading a store record\n");
    let section = sections.nth(1).unwrap();
    assert!(sections.next().is_none());
    section.split("\n### ").next().unwrap()
}

/// The item's request names its table by the name alone, and its reply holds no `TableId`. It rejects a text that
/// gives the reply to the table of the `instance:` line, in the help and in each of the README's two places, and one
/// that calls that line the proof of the place. The README's rule for a miss is read to the end of its rule for the
/// `instance:` line, and holds what that check does not see and the stop beside known work on the table.
#[test]
fn a_miss_is_given_to_the_name_s_table_and_not_to_the_one_described_ahead_of_it() {
    let readme = runbooks_readme();
    let readme = store_read_section(&readme);
    let miss = "and the key the read asked for";
    let named = "no table instance";
    let unseen = "This check does not see a table that was deleted";
    let stop = "Where somebody is at such work, or was since the reconciler wrote its line, take the reply as a \
                record that cannot be read";
    let places = [
        (
            "the help on a miss",
            HELP,
            miss,
            "`item unreadable`",
            &[named][..],
        ),
        (
            "README on a miss",
            readme,
            miss,
            "A decoded record proves",
            &[named, unseen, stop][..],
        ),
        (
            "README on the line",
            readme,
            "journal). Equal,",
            "Another",
            &[named][..],
        ),
    ];
    for (place, page, from, to, held) in places {
        let words: Vec<&str> = page.split_whitespace().collect();
        let page = words.join(" ").replace("`TableId`", "TableId");
        let (_, behind) = page.split_once(from).expect(place);
        let (said, _) = behind.split_once(to).expect(place);
        for given in [
            "in the table whose TableId the `instance:` line prints",
            "the reply behind the line is of the zone's store",
            "proof of the place",
        ] {
            assert!(
                !said.contains(given),
                "{place} gives the reply to the table described: {given}"
            );
        }
        for words in held {
            assert!(said.contains(words), "{place} leaves out `{words}`: {said}");
        }
    }
}

fn store_read_blocks(readme: &str) -> Vec<&str> {
    let blocks = store_read_section(readme).split("```bash\n").skip(1);
    blocks
        .map(|block| block.split("\n```\n").next().unwrap())
        .collect()
}

#[test]
fn readme_s_store_read_is_the_help_s_example_under_the_operator_file_s_names() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover/README.md");
    let readme = fs::read_to_string(path).unwrap();
    let expected = example_text()
        .replace("<profile>", "{store_read_profile}")
        .replace("<region>", "{region}")
        .replace("<table>", "{store_table}");
    assert_eq!(store_read_blocks(&readme), [expected.as_str()]);
}

const TABLE: &str = "#!/bin/bash\nprintf 'arg %s\\n' \"$@\" >&2\n\
     [ \"$AWS_IGNORE_CONFIGURED_ENDPOINT_URLS\" = true ] || exit 99\n\
     [ \"$LC_ALL\" = C ] || exit 96\n\
     [ \"$2\" != describe-table ] || [ -e \"$RECORD.place\" ] || exit 254\n\
     body=$RECORD.body; [ \"$2\" != describe-table ] || body=$RECORD.place\n\
     while [ $# -gt 1 ] && [ \"$1\" != --query ]; do shift; done\n\
     filter=$(printf '%s' \"$2\" | sed -E 's/(^|[^.A-Za-z])([A-Za-z])/\\1.\\2/g; \
     s/\\.\\[([^]]*)\\]/ | if . == null then null else [\\1] end/')\n\
     reply=$(jq -cs 'if length == 1 and (.[0] | type == \"object\") then .[0] else {} end' \
     \"$body\" 2> /dev/null) || reply='{}'\n\
     jq -rn --argjson reply \"$reply\" \"\\$reply | $filter | \
     if type == \\\"array\\\" then map(. // \\\"None\\\") | join(\\\"\\\\t\\\") else . // \\\"None\\\" end\"\n";

/// README's store read prints `no item:` for a reply that holds the table's name and no item. Malformed or
/// unrecognized replies produce `item unreadable`.
#[test]
fn readme_s_store_read_prints_no_item_for_a_reply_of_the_table_alone() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover/README.md");
    let readme = fs::read_to_string(path).unwrap();
    let [block] = <[&str; 1]>::try_from(store_read_blocks(&readme)).unwrap();
    let block = block
        .replace("{store_read_profile}", "read")
        .replace("{region}", "r")
        .replace("{store_table}", "t");
    let dir = scratch("store-read");
    let record = shard_record().encode();
    fs::write(dir.join("record"), &record).unwrap();
    fs::create_dir(dir.join("tmp")).unwrap();
    fs::create_dir(dir.join("bin")).unwrap();
    stand_in(&dir, "aws", TABLE);
    let fields = text(&decode(&["shard#7"], &record).stdout);
    let encoded = Command::new("base64")
        .arg("-w0")
        .arg(dir.join("record"))
        .output()
        .unwrap();
    let item = format!(
        "{{\"Item\":{{\"pk\":{{\"S\":\"shard#7\"}},\"ver\":{{\"N\":\"5\"}},\"val\":{{\"B\":\"{}\"}},\
         \"wid\":{{\"B\":\"AAAAAAAAAAAAAAAAAAAAAA==\"}}}},{CAPACITY}}}",
        text(&encoded.stdout)
    );
    let unreadable = (2, "item unreadable\n".to_owned());
    let cases = [
        ("the item", item.clone(), (0, format!("ver: 5\n{fields}"))),
        (
            "no item",
            format!("{{{CAPACITY}}}"),
            (2, "no item: shard#7\n".to_owned()),
        ),
        ("an empty body", String::new(), unreadable.clone()),
        (
            "an item with its key alone",
            format!("{{\"Item\":{{\"pk\":{{\"S\":\"shard#7\"}}}},{CAPACITY}}}"),
            unreadable.clone(),
        ),
        (
            "an item whose three attributes carry another type",
            item.replacen("\"N\"", "\"S\"", 1)
                .replacen("\"B\"", "\"S\"", 2),
            unreadable.clone(),
        ),
        (
            "the item under another key",
            item.replacen("shard#7", "shard#9", 1),
            unreadable.clone(),
        ),
        (
            "the item with no key",
            item.replacen("\"pk\":{\"S\":\"shard#7\"},", "", 1),
            unreadable.clone(),
        ),
        (
            "the item's reply cut short",
            item[..item.len() / 2].to_owned(),
            unreadable.clone(),
        ),
        (
            "an object of another form",
            "{\"status\":\"ok\"}".to_owned(),
            unreadable.clone(),
        ),
        (
            "a page",
            "<html><body>Sign in</body></html>".to_owned(),
            unreadable,
        ),
    ];
    let home =
        "{\"Table\":{\"TableName\":\"t\",\"TableId\":\"07070707-0707-0707-0707-070707070707\"}}";
    fs::write(dir.join("record.place"), home).unwrap();
    let mut differing = Vec::new();
    for (name, body, (status, outcome)) in cases {
        fs::write(dir.join("record.body"), body).unwrap();
        let output = run_script(&dir, "", &block, b"shard#7\n", "exit 97");
        let stderr = text(&output.stderr);
        let read = (
            output.status.code(),
            text(&output.stdout),
            asked(&stderr),
            decodes(&dir),
        );
        let wanted = (
            Some(status),
            format!("pk: shard#7\n{STORE}{outcome}"),
            request("shard#7"),
            1 + usize::from(status == 0),
        );
        if read != wanted {
            differing.push(format!("{name}: {read:?}, not {wanted:?}: {stderr}"));
        }
    }
    let other = "5d4c3b2a-1f0e-4d9c-8b7a-6f5e4d3c2b1a";
    let elsewhere =
        format!("pk: shard#7\ntable: t\nregion: r\ninstance: {other}\nno item: shard#7\n");
    let unplaced = "pk: shard#7\ntable: t\nregion: r\nplace unreadable\n";
    let places = [
        (
            "an empty table of the same name",
            Some(home.replace("07070707-0707-0707-0707-070707070707", other)),
            elsewhere.as_str(),
            request("shard#7"),
        ),
        (
            "a description request that fails",
            None,
            unplaced,
            place_request(),
        ),
        (
            "a description with no id",
            Some("{\"Table\":{\"TableName\":\"t\"}}".to_owned()),
            unplaced,
            place_request(),
        ),
        (
            "a description of another table",
            Some(home.replace("\"t\"", "\"u\"")),
            unplaced,
            place_request(),
        ),
        (
            "an empty description",
            Some(String::new()),
            unplaced,
            place_request(),
        ),
    ];
    fs::write(dir.join("record.body"), format!("{{{CAPACITY}}}")).unwrap();
    for (name, place, printed, asks) in places {
        match place {
            Some(place) => fs::write(dir.join("record.place"), place).unwrap(),
            None => fs::remove_file(dir.join("record.place")).unwrap(),
        }
        let output = run_script(&dir, "", &block, b"shard#7\n", "exit 97");
        let stderr = text(&output.stderr);
        let read = (
            output.status.code(),
            text(&output.stdout),
            asked(&stderr),
            decodes(&dir),
        );
        let wanted = (Some(2), printed.to_owned(), asks, 1);
        if read != wanted {
            differing.push(format!("{name}: {read:?}, not {wanted:?}: {stderr}"));
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

#[test]
fn the_store_read_s_blocks_are_those_of_the_operator_s_section_alone() {
    let example = "(\n  read -r pk\n)";
    let changed = "set -x\n(\n  read -r pk\n)";
    let document = |blocks: &[&str]| {
        let fenced = |block: &&str| format!("```bash\n{block}\n```\n");
        let section: Vec<String> = blocks.iter().map(fenced).collect();
        format!(
            "# Runbooks\n\n### Reading a store record\n\nRead it.\n\n{}\n### Reading the clock probe\n\n{}",
            section.join("\nThen:\n\n"),
            fenced(&example)
        )
    };
    assert_eq!(store_read_blocks(&document(&[changed])), [changed]);
    assert_eq!(
        store_read_blocks(&document(&[example, changed])),
        [example, changed]
    );
}

fn runbooks_readme() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover/README.md");
    fs::read_to_string(path).unwrap()
}

fn fenced<'a>(section: &'a str, info: &str) -> Vec<&'a str> {
    let open = format!("\n```{info}\n");
    let blocks = section.split(open.as_str()).skip(1);
    blocks
        .map(|block| block.split("\n```\n").next().unwrap())
        .collect()
}

/// `first_decode` returns the key and the repository-relative path from the store-record section's one `sh`
/// block that starts the decoder, and the content of the section's one `text` block with a final line feed.
///
/// # Panics
///
/// `first_decode` panics unless the section holds exactly one such `sh` block and exactly one `text` block.
fn first_decode(readme: &str) -> (&str, &str, String) {
    let section = store_read_section(readme);
    let commands: Vec<&str> = (fenced(section, "sh").into_iter())
        .filter(|block| block.starts_with("kestrike-record "))
        .collect();
    let [command] = commands[..] else {
        panic!("{commands:?}");
    };
    let (key, path) = (command.strip_prefix("kestrike-record '"))
        .and_then(|rest| rest.split_once("' < "))
        .unwrap_or_else(|| panic!("{command}"));
    let printed = fenced(section, "text");
    let [printed] = printed[..] else {
        panic!("{printed:?}");
    };
    (key, path, format!("{printed}\n"))
}

#[test]
fn readme_s_first_decode_prints_the_section_s_lines_for_a_pinned_volume_fixture() {
    let readme = runbooks_readme();
    let (key, path, printed) = first_decode(&readme);
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pinned = fs::read_to_string(crate_dir.join("format-fixtures.sha256")).unwrap();
    let fixture = path.strip_prefix("crates/kestrike/").unwrap();
    assert!(
        pinned.lines().any(|row| row
            .split_once("  ")
            .is_some_and(|(_, name)| name == fixture)),
        "{path} is no row of format-fixtures.sha256"
    );
    let stored = fs::read(crate_dir.join(fixture)).unwrap();
    assert_prints(key, &stored, &printed);
    assert!(
        printed.starts_with(&format!("key: {key}\nformat: ")),
        "{printed}"
    );
}

#[test]
fn the_first_decode_is_the_section_s_one_decoder_command_and_its_one_block_of_lines() {
    let document = "# Runbooks\n\n### Reading a store record\n\nBuild:\n\n```sh\n(\n  cargo build\n)\n```\n\nThen:\n\n\
                    ```sh\nkestrike-record 'volume#vol-0b' < crates/kestrike/a.rec\n```\n\n```text\nkey: \
                    volume#vol-0b\nformat: 2\n```\n\n```bash\n(\n  read -r pk\n)\n```\n\n### Reading the clock \
                    probe\n\n```text\nkey: other\n```\n";
    assert_eq!(
        first_decode(document),
        (
            "volume#vol-0b",
            "crates/kestrike/a.rec",
            "key: volume#vol-0b\nformat: 2\n".to_owned()
        )
    );
    assert_eq!(store_read_blocks(document), ["(\n  read -r pk\n)"]);
}

#[test]
fn readme_s_build_reads_the_revision_by_the_lines_of_the_binder_s_help() {
    let readme = runbooks_readme();
    let builds: Vec<&str> = (fenced(store_read_section(&readme), "sh").into_iter())
        .filter(|block| block.contains("cargo build"))
        .collect();
    let [build] = builds[..] else {
        panic!("{builds:?}");
    };
    let build: Vec<&str> = build.lines().map(str::trim_start).collect();
    let help = include_str!("../help/kestrike-bind.md");
    let stated: Vec<&str> = (fenced(help, "sh").into_iter())
        .filter(|block| block.contains("KESTRIKE_SOURCE_REVISION="))
        .collect();
    let [stated] = stated[..] else {
        panic!("{stated:?}");
    };
    let mut stated: Vec<&str> = stated.lines().map(str::trim_start).collect();
    let given = "KESTRIKE_SOURCE_REVISION=\"$revision\" cargo build ";
    assert_eq!(
        stated.pop(),
        Some(format!("{given}--locked --release -p kestrike --bin kestrike-bind").as_str())
    );
    let command = format!("{given}--release -p kestrike --bin kestrike-record --target-dir target");
    let mut wanted = vec!["("];
    wanted.extend(stated);
    wanted.extend([
        "rm -f -- target/release/kestrike-record &&",
        command.as_str(),
        ")",
    ]);
    assert_eq!(build, wanted);
    let sentence = command
        .strip_prefix("KESTRIKE_SOURCE_REVISION=\"$revision\" ")
        .unwrap();
    assert!(readme.contains(&format!("then run\n`{sentence}`,")));
}

/// `needed` returns the `DT_NEEDED` names of an ELF64 little-endian `image` in file order. It reads each name
/// from the `PT_LOAD` segment that maps the `DT_STRTAB` address.
#[cfg(target_arch = "aarch64")]
fn needed(image: &[u8]) -> Vec<String> {
    let word = |at: usize| u64::from_le_bytes(image[at..at + 8].try_into().unwrap()) as usize;
    let half = |at: usize| usize::from(u16::from_le_bytes(image[at..at + 2].try_into().unwrap()));
    assert_eq!(&image[..6], b"\x7fELF\x02\x01");
    let (table, size, count) = (word(0x20), half(0x36), half(0x38));
    let segments: Vec<(u32, usize, usize, usize)> = (0..count)
        .map(|index| {
            let at = table + index * size;
            let kind = u32::from_le_bytes(image[at..at + 4].try_into().unwrap());
            (kind, word(at + 8), word(at + 16), word(at + 32))
        })
        .collect();
    let (_, dynamic, _, length) = *segments.iter().find(|segment| segment.0 == 2).unwrap();
    let entries: Vec<(usize, usize)> = (0..length / 16)
        .map(|index| (word(dynamic + 16 * index), word(dynamic + 16 * index + 8)))
        .collect();
    let address = entries.iter().find(|entry| entry.0 == 5).unwrap().1;
    let (_, offset, start, _) = *(segments.iter())
        .find(|&&(kind, _, start, length)| kind == 1 && (start..start + length).contains(&address))
        .unwrap();
    let strings = &image[offset + address - start..];
    (entries.iter().filter(|entry| entry.0 == 1))
        .map(|&(_, name)| {
            let end = strings[name..].iter().position(|&byte| byte == 0).unwrap();
            text(&strings[name..name + end])
        })
        .collect()
}

#[cfg(target_arch = "aarch64")]
#[test]
fn readme_names_the_shared_libraries_an_aarch64_decoder_asks_its_loader_for() {
    let readme = runbooks_readme();
    let section = store_read_section(&readme).replace('\n', " ");
    let (_, rest) = section
        .split_once("a build on aarch64 names seven, ")
        .unwrap();
    let (list, _) = rest.split_once(", and the loader takes each").unwrap();
    let mut named: Vec<&str> = list.split('`').skip(1).step_by(2).collect();
    let image = fs::read(env!("CARGO_BIN_EXE_kestrike-record")).unwrap();
    let asked = needed(&image);
    let mut asked: Vec<&str> = (asked.iter().map(String::as_str))
        .filter(|name| !name.starts_with("ld-linux-"))
        .collect();
    named.sort_unstable();
    asked.sort_unstable();
    assert_eq!(named.len(), 7, "{list}");
    assert_eq!(named, asked);
}

const LISTINGS: &str = "#!/bin/bash\nprintf 'arg %s\\n' \"$@\" >&2\n\
     [ \"$AWS_IGNORE_CONFIGURED_ENDPOINT_URLS\" = true ] || exit 99\n\
     case $2 in describe-volumes) eval \"$VOLUMES\";; describe-volume-status) eval \"$STATUSES\";; \
     *) exit 98;; esac\n";

fn listing_request(action: &str, query: &str) -> String {
    [
        "ec2",
        action,
        "--profile",
        "read",
        "--region",
        "r",
        "--filters",
        "Name=availability-zone,Values=z",
        "--query",
        query,
        "--output",
        "text",
    ]
    .iter()
    .map(|arg| format!("arg {arg}\n"))
    .collect()
}

#[test]
fn readme_s_listing_join_prints_one_line_a_volume_and_fails_on_a_listing_it_cannot_judge() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover/README.md");
    let readme = fs::read_to_string(path).unwrap();
    let mut sections = readme.split("\n### Joining the zone's two volume listings\n");
    let section = sections.nth(1).unwrap();
    assert!(sections.next().is_none());
    let section = section.split("\n## ").next().unwrap();
    let section = section.split("\n### ").next().unwrap();
    let mut blocks = section.split("```bash\n").skip(1);
    let form = blocks.next().unwrap().split("\n```\n").next().unwrap();
    assert!(blocks.next().is_none());
    let form = form
        .replace("{ec2_read_profile}", "read")
        .replace("{region}", "r")
        .replace("{zone_name}", "z");
    let dir = scratch("listing-join");
    fs::create_dir(dir.join("tmp")).unwrap();
    fs::create_dir(dir.join("bin")).unwrap();
    stand_in(&dir, "aws", LISTINGS);
    let asked_both = format!(
        "{}{}",
        listing_request("describe-volumes", "Volumes[].[VolumeId, State]"),
        listing_request(
            "describe-volume-status",
            "VolumeStatuses[].[VolumeId, VolumeStatus.Status]"
        )
    );
    let volumes = "vol-0d\\tcreating\\nvol-0b\\terror\\nvol-0c\\tavailable\\nvol-0a\\tin-use\\n";
    let statuses = "vol-0e\\tok\\nvol-0c\\tinsufficient-data\\nvol-0a\\tok\\nvol-0b\\timpaired\\n";
    let joined = "vol-0a\tin-use\tok\nvol-0b\terror\timpaired\n\
                  vol-0c\tavailable\tinsufficient-data\nvol-0d\tcreating\tnone\n";
    let listed = |rows: &str| format!("printf '{rows}'");
    let failed = (2, "listing failed\n");
    let cases = [
        ("", listed(volumes), listed(statuses), (0, joined)),
        (
            "",
            listed(&format!("{volumes}vol-0a\\tin-use\\n")),
            listed(&format!("{statuses}vol-0a\\tok\\n")),
            (0, joined),
        ),
        ("", "true".to_owned(), "true".to_owned(), (0, "")),
        (
            "",
            listed(&format!("{volumes}vol-0a\\terror\\n")),
            listed(statuses),
            failed,
        ),
        (
            "",
            listed(volumes),
            listed(&format!("{statuses}vol-0a\\timpaired\\n")),
            failed,
        ),
        (
            "",
            listed(&format!("{volumes}vol-0f\\tgone\\n")),
            listed(statuses),
            failed,
        ),
        (
            "",
            listed(volumes),
            listed(&format!("{statuses}vol-0d\\tunknown\\n")),
            failed,
        ),
        (
            "",
            listed(&format!("{volumes}None\\tin-use\\n")),
            listed(statuses),
            failed,
        ),
        (
            "",
            listed(&format!("{volumes}vol-0f\\n")),
            listed(statuses),
            failed,
        ),
        (
            "",
            listed(&format!("{volumes}vol-0f\\tin-use\\tin-use\\n")),
            listed(statuses),
            failed,
        ),
        (
            "",
            format!("{}; exit 254", listed(volumes)),
            listed(statuses),
            failed,
        ),
        (
            "",
            listed(volumes),
            format!("{}; exit 254", listed(statuses)),
            failed,
        ),
        (
            "join() { echo vol-0a; return 1; }",
            listed(volumes),
            listed(statuses),
            failed,
        ),
        (
            "declare -u rows",
            listed(&format!("{volumes}vol-0f\\tgone\\n")),
            listed(statuses),
            failed,
        ),
        (
            "declare -l rows",
            listed(volumes),
            listed(&format!("{statuses}vol-0d\\tunknown\\n")),
            failed,
        ),
        (
            "declare -u rows",
            listed(volumes),
            listed(statuses),
            (0, joined),
        ),
        (
            "declare -n dir=HOME rows=PATH",
            listed(volumes),
            listed(statuses),
            (0, joined),
        ),
        ("readonly rows", listed(volumes), listed(statuses), failed),
        ("readonly dir", listed(volumes), listed(statuses), failed),
    ];
    for (shadow, volumes, statuses, (status, printed)) in cases {
        let prefix = format!(
            "export VOLUMES=\"$1\" STATUSES=\"$2\" AWS_ENDPOINT_URL_EC2=http://127.0.0.1:9\n{shadow}"
        );
        let case = format!("{shadow} {volumes} {statuses}");
        let script = format!("set -- {volumes:?} {statuses:?}\n{prefix}");
        let output = run_script(&dir, &script, &form, b"", "exit 97");
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{case}: {stderr}");
        assert_eq!(text(&output.stdout), printed, "{case}: {stderr}");
        let both = !volumes.ends_with("exit 254");
        let wanted = match both {
            _ if shadow.starts_with("readonly ") => "",
            true => asked_both.as_str(),
            false => {
                &asked_both[..asked_both
                    .find("arg ec2\narg describe-volume-status")
                    .unwrap()]
            }
        };
        assert_eq!(asked(&stderr), wanted, "{case}");
    }
}

/// The two bash forms of RB-unknown-write's section on capturing a shard-record read, the capture and the check,
/// under the names the cases give the operator file's parameters.
fn capture_forms() -> (String, String) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/runbooks/failover/RB-unknown-write.md");
    let runbook = fs::read_to_string(path).unwrap();
    let mut sections = runbook.split("\n### Capturing a shard-record read\n");
    let section = sections.nth(1).unwrap();
    assert!(sections.next().is_none());
    let section = section.split("\n### ").next().unwrap();
    let forms: Vec<String> = section
        .split("```bash\n")
        .skip(1)
        .map(|form| {
            form.split("\n```\n")
                .next()
                .unwrap()
                .replace("{store_read_profile}", "read")
                .replace("{region}", "r")
                .replace("{store_table}", "t")
        })
        .collect();
    let [capture, check] = <[String; 2]>::try_from(forms).unwrap();
    (capture, check)
}

fn capture_request(pk: &str) -> String {
    let key = format!("{{\"pk\":{{\"S\":\"{pk}\"}}}}");
    [
        "dynamodb",
        "get-item",
        "--profile",
        "read",
        "--region",
        "r",
        "--table-name",
        "t",
        "--consistent-read",
        "--key",
        &key,
        "--return-consumed-capacity",
        "TOTAL",
        "--output",
        "json",
    ]
    .iter()
    .map(|arg| format!("arg {arg}\n"))
    .collect()
}

/// The names of the files in `dir` that a capture saved, in order.
fn captures(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".reply") || name.ends_with(".read"))
        .collect();
    names.sort();
    names
}

/// The value of the line of `printed` that opens with `name`.
fn line_of(printed: &str, name: &str) -> String {
    let mut lines = printed.lines().filter_map(|line| line.strip_prefix(name));
    let value = lines.next().unwrap().to_owned();
    assert!(lines.next().is_none(), "{printed}");
    value
}

const CAPACITY: &str = "\"ConsumedCapacity\":{\"TableName\":\"t\",\"CapacityUnits\":1.0}";

const WIDE: &str = "wide() { local e=$'\\xc3\\xa9'; [ ${#e} -eq 2 ] || echo wide >> \"$TRACE.wide\"; \
     [ \"$(command printenv LC_ALL)\" = C ] || echo child >> \"$TRACE.wide\"; }\n\
     date() { wide; command date \"$@\"; }\nsed() { wide; command sed \"$@\"; }";

fn zeros(bytes: usize) -> String {
    let tail = ["", "AA==", "AAA="][bytes % 3];
    format!("{}{tail}", "AAAA".repeat(bytes / 3))
}

/// A capture makes one request and keeps the whole reply once with its key and times; the check reads the saved
/// reply alone, makes no request, and decodes the saved value only behind the envelope check.
#[test]
fn the_unknown_write_runbook_s_capture_keeps_each_reply_once_and_its_check_reads_the_saved_reply() {
    let dir = example_dir("capture");
    let (capture, check) = capture_forms();
    let fields = text(&decode(&["shard#7"], &shard_record().encode()).stdout);
    let encoded = Command::new("base64")
        .arg("-w0")
        .arg(dir.join("record"))
        .output()
        .unwrap();
    let b64 = text(&encoded.stdout);
    let wid = "{\"B\":\"AAAAAAAAAAAAAAAAAAAAAA==\"}";
    let item = |pk: &str, ver: &str, val: &str, wid: &str| {
        format!(
            "{{\"Item\":{{\"pk\":{pk},\"ver\":{ver},\"val\":{val},\"wid\":{wid}}},{CAPACITY}}}\n"
        )
    };
    let pk = "{\"S\":\"shard#7\"}";
    let ver = "{\"N\":\"5\"}";
    let val = format!("{{\"B\":\"{b64}\"}}");
    let good = item(pk, ver, &val, wid);
    let decoded = |ver: &str| (0, format!("ver: {ver}\n{fields}"));
    let unreadable = (2, "item unreadable\n".to_owned());
    let top = "{\"N\":\"18446744073709551615\"}";
    let mut cases = vec![
        (good.clone(), decoded("5")),
        (item(pk, top, &val, wid), decoded("18446744073709551615")),
        (
            item(pk, ver, "{\"B\":\"AAAA\"}", wid),
            (1, "ver: 5\nval: AAAA\n".to_owned()),
        ),
        (
            format!("{{{CAPACITY}}}\n"),
            (2, "no item: shard#7\n".to_owned()),
        ),
    ];
    // Each of these values is canonical base64 and decodes to 409,600 bytes or fewer, so it passes the envelope
    // check. The decoder refuses the decoded bytes with status 1.
    for held in ["AA==".to_owned(), "AAA=".to_owned(), zeros(409_600)] {
        let refused = (1, format!("ver: 5\nval: {held}\n"));
        let val = format!("{{\"B\":\"{held}\"}}");
        cases.push((item(pk, ver, &val, wid), refused));
    }
    let lined = |value: &str| format!("{{\"B\":\"{value}\"}}");
    let past = lined(&zeros(409_601));
    for reply in [
        String::new(),
        "{}\n".to_owned(),
        "[]\n".to_owned(),
        "None\n".to_owned(),
        format!("{good}{good}"),
        good.replace(&format!(",{CAPACITY}"), ""),
        format!("{{\"Item\":null,{CAPACITY}}}\n"),
        item("{\"S\":\"shard#8\"}", ver, &val, wid),
        item("{\"S\":\"shard#7\",\"N\":\"7\"}", ver, &val, wid),
        item("\"shard#7\"", ver, &val, wid),
        item(pk, "{\"N\":\"0\"}", &val, wid),
        item(pk, "{\"N\":\"05\"}", &val, wid),
        item(pk, "{\"N\":5}", &val, wid),
        item(pk, "{\"S\":\"5\"}", &val, wid),
        item(pk, "{\"N\":\"18446744073709551616\"}", &val, wid),
        item(pk, "{\"N\":\"100000000000000000000\"}", &val, wid),
        item(pk, ver, "{\"S\":\"AAAA\"}", wid),
        item(pk, ver, "{\"B\":\"\"}", wid),
        item(pk, ver, "{\"B\":\"!!!!\"}", wid),
        item(pk, ver, "{\"B\":\"AAAAA\"}", wid),
        item(pk, ver, &val, "{\"B\":\"AAAAAAAAAAAAAAAAAAAA\"}"),
        item(pk, ver, &val, "{\"B\":\"AAAAAAAAAAAAAAAAAAAAAB==\"}"),
        item(pk, ver, &val, "{\"S\":\"AAAAAAAAAAAAAAAAAAAAAA==\"}"),
        item(pk, ver, &val, "null"),
        item(pk, "{\"N\":\"5\\n\"}", &val, wid),
        item(pk, "{\"N\":\"1\\nowner: 9\"}", &val, wid),
        item(pk, ver, &lined(&format!("{b64}\\n")), wid),
        item(pk, ver, &lined(&format!("garbage\\n{b64}")), wid),
        item(pk, ver, &val, &lined("AAAAAAAAAAAAAAAAAAAAAA==\\n")),
        item(pk, ver, &val, &lined("garbage\\nAAAAAAAAAAAAAAAAAAAAAA==")),
        item(pk, ver, &lined("AB=="), wid),
        item(pk, ver, &lined("AAB="), wid),
        item(pk, ver, &past, wid),
    ] {
        cases.push((reply, unreadable.clone()));
    }
    let control = run_script(
        &dir,
        WIDE,
        "date > /dev/null; sed -n p /dev/null",
        b"",
        "exit 97",
    );
    assert_eq!(control.status.code(), Some(0), "{}", text(&control.stderr));
    let marked = match fs::read_to_string(dir.join("trace.wide")) {
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        read => read.unwrap(),
    };
    fs::remove_file(dir.join("trace.wide"))
        .or_else(|error| match error.kind() {
            ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        })
        .unwrap();
    let under =
        ["declare -n LC_ALL=other", "declare -l LC_ALL"].map(|state| format!("{WIDE}\n{state}"));
    let mut stated = Vec::new();
    if marked == "wide\nchild\nwide\nchild\n" {
        stated.extend(
            under
                .iter()
                .map(|prefix| (prefix.as_str(), cases[0].clone())),
        );
    } else {
        assert_eq!(marked, "child\nchild\n");
        let reason = "this host holds no en_US.UTF-8 locale for the cases that hold LC_ALL under a name \
                      reference or the lowercase attribute";
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "not run: {reason}"
        );
        eprintln!("not run: {reason}");
    }
    // The last case reads the first reply in a shell that holds `pk` as a name reference to `base`, a name that
    // both forms assign: each form removes the reference ahead of its read.
    let aliased = ("declare -n pk=base", cases[0].clone());
    let cases = cases
        .into_iter()
        .map(|case| (WIDE, case))
        .chain(stated)
        .chain([aliased]);
    for (prefix, (reply, (status, outcome))) in cases {
        fs::write(dir.join("record.reply"), &reply).unwrap();
        let output = run_script(
            &dir,
            prefix,
            &capture,
            b"shard#7\n",
            "cat \"$RECORD.reply\"",
        );
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{reply}: {stderr}");
        assert_eq!(asked(&stderr), capture_request("shard#7"), "{reply}");
        assert_eq!(decodes(&dir), 1, "{reply}");
        let printed = text(&output.stdout);
        let name = line_of(&printed, "saved: ");
        let times = [
            line_of(&printed, "issued: "),
            line_of(&printed, "replied: "),
        ];
        assert_eq!(name, format!("shard-7.{}", times[0]), "{reply}");
        let read = format!("pk: shard#7\nissued: {}\nreplied: {}\n", times[0], times[1]);
        assert_eq!(
            printed,
            format!(
                "pk: shard#7\nissued: {}\nsaved: {name}\nreplied: {}\n",
                times[0], times[1]
            )
        );
        let saved = |end: &str| fs::read_to_string(dir.join(format!("{name}.{end}"))).unwrap();
        assert_eq!(saved("reply"), reply);
        assert_eq!(saved("read"), read, "{reply}");
        let checked = run_script(
            &dir,
            prefix,
            &check,
            format!("{name}\n").as_bytes(),
            "exit 97",
        );
        let stderr = text(&checked.stderr);
        assert_eq!(checked.status.code(), Some(status), "{reply}: {stderr}");
        let wanted = match status {
            2 => outcome,
            _ => format!("{read}{outcome}"),
        };
        assert_eq!(text(&checked.stdout), wanted, "{reply}");
        assert_eq!(asked(&stderr), "", "{reply}");
        assert_eq!(decodes(&dir), usize::from(status < 2), "{reply}");
        assert_eq!(saved("reply"), reply);
        assert_eq!(saved("read"), read, "{reply}");
        assert!(
            !dir.join("trace.wide").exists(),
            "{prefix}: a form ran, or started a program, under another locale than C"
        );
    }
    let kept = captures(&dir);
    for (prefix, entered) in [
        ("", "shard#07\n"),
        ("", "volume#vol-0a\n"),
        ("", "shard#7"),
        ("readonly pk='shard#9'", "shard#7\n"),
        ("readonly base=kept", "shard#7\n"),
        ("readonly LC_ALL=en_US.UTF-8", "shard#7\n"),
    ] {
        let output = run_script(&dir, prefix, &capture, entered.as_bytes(), "exit 97");
        let stderr = text(&output.stderr);
        let case = format!("{prefix} {entered:?}");
        assert_eq!(output.status.code(), Some(2), "{case}: {stderr}");
        assert_eq!(text(&output.stdout), "key refused\n", "{case}");
        assert_eq!(asked(&stderr), "", "{case}");
        assert_eq!(captures(&dir), kept, "{case}");
        let refusals: Vec<&str> = (stderr.lines())
            .filter(|line| line.starts_with("kestrike-record: "))
            .collect();
        let said = [no_key("shard#07")];
        let wanted: &[String] = if entered == "shard#07\n" { &said } else { &[] };
        assert_eq!(refusals, wanted, "{case}");
        let _ = decodes(&dir);
    }
    let failed = run_script(&dir, "", &capture, b"shard#7\n", "echo partial; exit 254");
    let printed = text(&failed.stdout);
    let name = line_of(&printed, "saved: ");
    assert_eq!(failed.status.code(), Some(2), "{printed}");
    assert!(
        printed.ends_with(&format!("saved: {name}\nread failed\n")),
        "{printed}"
    );
    assert_eq!(asked(&text(&failed.stderr)), capture_request("shard#7"));
    let partial = fs::read_to_string(dir.join(format!("{name}.reply"))).unwrap();
    assert_eq!(partial, "partial\n");
    assert!(!dir.join(format!("{name}.read")).exists());
    for name in [name.as_str(), "absent", ""] {
        let checked = run_script(&dir, "", &check, format!("{name}\n").as_bytes(), "exit 97");
        assert_eq!(checked.status.code(), Some(2), "{name}");
        assert_eq!(text(&checked.stdout), "no capture\n", "{name}");
        assert_eq!(asked(&text(&checked.stderr)), "", "{name}");
    }
    fs::write(dir.join("record.reply"), &good).unwrap();
    // These two runs turn the harness's noclobber off, so the refusal of a taken name is the capture's own.
    let fixed = "set +C\ndate() { echo 20260101T000000.000000000Z; }";
    let first = run_script(&dir, fixed, &capture, b"shard#7\n", "cat \"$RECORD.reply\"");
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    fs::write(dir.join("record.reply"), format!("{{{CAPACITY}}}\n")).unwrap();
    let kept = captures(&dir);
    let second = run_script(&dir, fixed, &capture, b"shard#7\n", "cat \"$RECORD.reply\"");
    assert_eq!(second.status.code(), Some(2));
    assert_eq!(text(&second.stdout), "read failed\n");
    assert_eq!(asked(&text(&second.stderr)), "");
    assert_eq!(captures(&dir), kept);
    let twice = dir.join("shard-7.20260101T000000.000000000Z.reply");
    assert_eq!(fs::read_to_string(twice).unwrap(), good);
    let name = b"shard-7.20260101T000000.000000000Z\n";
    let _ = decodes(&dir);
    let read = run_script(&dir, "", &check, name, "exit 97");
    assert_eq!(read.status.code(), Some(0), "{}", text(&read.stderr));
    assert_eq!(decodes(&dir), 1);
    let held = run_script(&dir, "readonly LC_ALL=en_US.UTF-8", &check, name, "exit 97");
    assert_eq!(held.status.code(), Some(2), "{}", text(&held.stderr));
    assert_eq!(text(&held.stdout), "no capture\n");
    assert_eq!(asked(&text(&held.stderr)), "");
    assert_eq!(decodes(&dir), 0);
}

/// `builds` through the binary. The case stands in a module of its own, so the test inventory names it as a
/// case the target must hold.
mod builds {
    use kestrike::failover::rollout::builds::{Entry, Key, Origin};
    use kestrike::failover::rollout::capture::{end, head, item, page};
    use kestrike::failover::standbys::Zone;

    use super::*;

    const TABLE_ID: &str = "01234567-89ab-cdef-1032-547698badcfe";
    const STAMP: &str = "20270102T131500Z";

    fn entry(byte: u8) -> Entry {
        Entry::declared(Key::new(Zone(7), "reconciler", [byte; 32]).unwrap(), None)
    }

    /// A capture of one page that holds the entries of two builds and, where `origin` names a table, the
    /// origin of that table.
    fn capture(origin: Option<&str>) -> String {
        let entries = [entry(0x11), entry(0x22)];
        let mut text = head("kestrike-store", TABLE_ID);
        let builds = 2 + usize::from(origin.is_some());
        text.push_str(&page(1, (None, None), (builds + 1, builds), STAMP));
        for entry in &entries {
            text.push_str(&item(&entry.key().to_string(), Some((1, &entry.encode()))));
        }
        if let Some(table) = origin {
            let origin = Origin::new(table).unwrap().encode();
            text.push_str(&item("build#origin", Some((1, &origin))));
        }
        text.push_str(&end(1, builds + 1, builds));
        text
    }

    /// `kestrike-record builds` reads a capture from standard input and no key. For a whole capture with its
    /// table's origin it prints both entries' sets on standard output, a file of sets the inspector's
    /// `formats listed` reads, then on standard error one line an entry, the count and the verdict `whole`,
    /// and exits 0. Without the origin, and with the origin of another table, it prints the same sets and
    /// lines, a verdict that opens `not whole from the start`, and exits 1. A capture that lost its end line
    /// prints no set, names the line and exits 1. A word behind `builds` and a capture that is no text are
    /// usage faults: status 2, the usage and nothing on standard output.
    #[test]
    fn builds_prints_the_sets_of_a_capture_and_ends_0_only_for_a_whole_list() {
        let sets = format!("{}{}", entry(0x11).set(), entry(0x22).set());
        let place = format!(
            "table \"kestrike-store\", TableId {TABLE_ID}, pages read from {STAMP} to {STAMP}"
        );
        let lines = |verdict: &str| {
            let keyed = [0x11u8, 0x22].map(|byte| {
                let digits = format!("{byte:02x}").repeat(32);
                format!(
                    "kestrike-record: build entry build#7#reconciler#{digits}: kind=reconciler zone=7 \
                     executable-sha256={digits} revision=unrecorded\n"
                )
            });
            format!(
                "{}kestrike-record: entries=2\nkestrike-record: {verdict}; {place}\n",
                keyed.concat()
            )
        };
        let whole = decode(&["builds"], capture(Some(TABLE_ID)).as_bytes());
        assert_eq!(whole.status.code(), Some(0), "{}", text(&whole.stderr));
        assert_eq!(text(&whole.stdout), sets);
        assert_eq!(
            text(&whole.stderr),
            lines(
                "whole: the table was read whole, every entry decodes and the origin is this table's; a build \
                 that wrote to the table and put no entry is not named"
            )
        );
        let dir = scratch("builds");
        fs::write(dir.join("sets"), &whole.stdout).unwrap();
        let listed = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
            .args(["formats", "listed"])
            .arg(dir.join("sets"))
            .output()
            .unwrap();
        assert_eq!(listed.status.code(), Some(0), "{}", text(&listed.stderr));
        assert_eq!(text(&listed.stdout), sets);

        let restored = "8c2b0d9e-6f1a-4c3e-9b7d-2a5e4f6c1d03";
        let verdicts = [
            (
                None,
                "not whole from the start: the capture holds no build#origin, so the list says nothing of the \
                 builds that wrote to the table before its first entry"
                    .to_owned(),
            ),
            (
                Some(restored),
                format!(
                    "not whole from the start: build#origin names the table {restored}, so it was made in \
                     another table than this one"
                ),
            ),
        ];
        for (origin, verdict) in verdicts {
            let output = decode(&["builds"], capture(origin).as_bytes());
            assert_eq!(output.status.code(), Some(1), "{verdict}");
            assert_eq!(text(&output.stdout), sets, "{verdict}");
            assert_eq!(text(&output.stderr), lines(&verdict), "{verdict}");
        }

        let whole = capture(Some(TABLE_ID));
        let cut = &whole[..whole.rfind("end pages=").unwrap()];
        let output = decode(&["builds"], cut.as_bytes());
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty(), "{}", text(&output.stdout));
        assert_eq!(
            text(&output.stderr),
            "kestrike-record: not whole: the capture ends at line 6, ahead of its end line\n"
        );

        let behind = decode(&["builds", "shard#7"], whole.as_bytes());
        assert_usage("a word behind builds", &behind);
        assert!(text(&behind.stderr).starts_with("kestrike-record: builds takes no argument\n"));
        let unread = decode(&["builds"], &[0xff, 0xfe]);
        assert_usage("a capture that is no text", &unread);
        assert!(text(&unread.stderr).starts_with("kestrike-record: reading standard input: "));
    }
}
