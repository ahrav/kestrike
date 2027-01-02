//! `kestrike-record <key>` decodes the bytes of one store item's `val`, read from standard input, as the record its
//! key names.
//!
//! It prints a value only after the record's own decoder accepts it (`Record::decode` of the shard record, the volume
//! record, the coverage page, the census and the replacement receipt), and only where the record names the key's
//! shard, volume or zone. For a coverage page, the key selects the decoder alone.
//!
//! `kestrike-record builds` reads no key: standard input holds a capture of a table's build entries, as
//! `kestrike-reconciler builds-capture` writes one, and the word prints the list the capture gives
//! (`kestrike::failover::rollout::capture::list`): on standard output each entry's set, a file of sets that
//! `kestrike-inspect formats listed` reads, and on standard error one line an entry, the count and the
//! verdict. It ends 0 only for the verdict `whole` and 1 for every other verdict.
//!
//! `kestrike-record format-set` reads no key and no value: it prints the SHA-256 of the decoder's own executable
//! and the format set its build declares, through the word that the programs beside the inspector share
//! (`kestrike::failover::rollout::print::word`). The inspector holds a word of its own, which prints through
//! the same text of a set and through no call of that word.

use std::borrow::Cow;
use std::ffi::OsString;
use std::fmt::Display;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::process::ExitCode;

use kestrike::failover::evidence::Pair;
use kestrike::failover::identity::Key as ReservationKey;
use kestrike::failover::loss::{Cause, FenceMark, JudgedTenure, Phase, Receipt, Request};
use kestrike::failover::records::{
    AttachmentEvent, CodecError, CoveragePage, CreationSource, EventKind, Label, LabelState,
    Layout, Lineage, Modification, NamedCheckpoint, Record, RecordedPair, ShardRecord,
    StatedLimits, Suffix, TenureBinding, VolumeId, VolumeRecord, VolumeState,
};
use kestrike::failover::retire::Target;
use kestrike::failover::rollout::Family;
use kestrike::failover::rollout::capture;
use kestrike::failover::standbys::{Census, Entry, Zone};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::dynamo::text;
use kestrike::storage::store::{ITEM_LIMIT, Key};
use kestrike::version::{self, Access, Format};

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 6] = [
    Format::Family(Family::ShardRecord, Access::Reads),
    Format::Family(Family::VolumeRecord, Access::Reads),
    Format::Family(Family::CoveragePage, Access::Reads),
    Format::Family(Family::Census, Access::Reads),
    Format::Family(Family::Receipt, Access::Reads),
    Format::Family(Family::AttachmentEra, Access::Reads),
];

const HELP: &str = include_str!("../../help/kestrike-record.txt");

const USAGE: &str = "usage: kestrike-record <key> < value, where <key> is shard#<shard>, volume#<volume id>, \
                     page#<shard>#<page>, standbys#<zone> or replacement#<shard> and standard input holds the \
                     item's val bytes; kestrike-record builds < capture lists the build entries of a \
                     capture; kestrike-record --help prints the help";

/// The entry bytes of a coverage page that one `bytes` line prints.
const BYTES_PER_LINE: usize = 32;

enum Refused {
    Codec(CodecError),
    /// The decoded record's own key, whose shard, volume or zone differs from the given key's.
    Names(Key),
}

/// Each `KINDS` entry pairs a record magic with its diagnostic name and key syntax.
const KINDS: [(&[u8; 4], &str, &str); 5] = [
    (b"SHRD", "a shard record", "shard#<shard>"),
    (b"VOLR", "a volume record", "volume#<volume id>"),
    (b"PAGE", "a coverage page", "page#<shard>#<page>"),
    (b"STBY", "a standby census", "standbys#<zone>"),
    (b"RPLC", "a replacement receipt", "replacement#<shard>"),
];

fn kind(key: &Key) -> (&'static [u8; 4], &'static str, &'static str) {
    KINDS[match key {
        Key::Shard(_) => 0,
        Key::Volume(_) => 1,
        Key::Page(..) => 2,
        Key::Standbys(_) => 3,
        Key::Replacement(_) => 4,
    }]
}

/// The symbols of each line but the last that `base64` writes where no option sets another width.
const BASED_COLUMNS: usize = 76;

/// The digits of each line but the last that `xxd -p` writes where no option sets another width.
const HEXED_COLUMNS: usize = 60;

/// `flat` returns the symbols of `text` as one line, without an optional trailing line feed: the text itself
/// where it holds no other line feed, and the join of its lines where they hold `columns` symbols each and one
/// to `columns` in the last. `flat` returns `None` for lines of another form.
fn flat(text: &[u8], columns: usize) -> Option<Cow<'_, [u8]>> {
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    if !text.contains(&b'\n') {
        return Some(Cow::Borrowed(text));
    }
    let lines = text.chunks_exact(columns + 1);
    let last = lines.remainder();
    if last.is_empty() || lines.clone().any(|line| line[columns] != b'\n') {
        return None;
    }
    // A line feed in any other place stays among the symbols, and the caller's alphabet refuses it.
    let symbols = lines.flat_map(|line| &line[..columns]);
    Some(Cow::Owned(symbols.chain(last).copied().collect()))
}

/// `unbased` decodes `text` as standard base64: one or more four-symbol groups, `=` padding in the last group
/// only, and an optional trailing line feed. The symbols stand on one line of any length, or in lines of
/// [`BASED_COLUMNS`] symbols with one to [`BASED_COLUMNS`] in the last. `unbased` returns `None` for other input.
fn unbased(text: &[u8]) -> Option<Vec<u8>> {
    let text = flat(text, BASED_COLUMNS)?;
    if text.is_empty() || !text.len().is_multiple_of(4) {
        return None;
    }
    let groups = text.len() / 4;
    let mut bytes = Vec::with_capacity(groups.saturating_mul(3));
    for (index, group) in text.as_chunks::<4>().0.iter().enumerate() {
        let pad = group
            .iter()
            .rev()
            .take_while(|&&symbol| symbol == b'=')
            .count();
        if pad > 2 || (pad > 0 && index + 1 != groups) {
            return None;
        }
        let mut word = 0u32;
        for &symbol in &group[..4 - pad] {
            let six = match symbol {
                b'A'..=b'Z' => symbol - b'A',
                b'a'..=b'z' => symbol - b'a' + 26,
                b'0'..=b'9' => symbol - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            word = (word << 6) | u32::from(six);
        }
        // The shift moves a padded group's symbols to the top of its 24 bits, so the decoded bytes lead.
        let decoded = (word << (6 * pad)).to_be_bytes();
        bytes.extend_from_slice(&decoded[1..4 - pad]);
    }
    Some(bytes)
}

/// `unhexed` accepts one or more pairs of case-insensitive hexadecimal digits followed by an optional line feed
/// and returns the bytes they spell. The digits stand on one line of any length, or in lines of
/// [`HEXED_COLUMNS`] digits with one to [`HEXED_COLUMNS`] in the last. `unhexed` returns `None` for other input.
fn unhexed(text: &[u8]) -> Option<Vec<u8>> {
    let text = flat(text, HEXED_COLUMNS)?;
    if text.is_empty() || !text.len().is_multiple_of(2) {
        return None;
    }
    let digit = |symbol: u8| char::from(symbol).to_digit(16);
    (text.as_chunks::<2>().0.iter())
        .map(|&[high, low]| u8::try_from((digit(high)? << 4) | digit(low)?).ok())
        .collect()
}

/// `slip` tests `value` against each condition in source order and returns the cause and remedy of the first
/// condition that holds. `slip` returns `None` when none holds.
fn slip(key: &Key, value: &[u8], error: CodecError) -> Option<[String; 2]> {
    let (magic, name, form) = kind(key);
    let opens = |bytes: &[u8]| {
        (KINDS.iter())
            .find(|(magic, _, _)| bytes.starts_with(*magic))
            .map(|(_, spelled, _)| *spelled)
    };
    if let Some(rest) = value.strip_suffix(b"\n")
        && !matches!(decoded(key, rest), Err(Refused::Codec(_)))
    {
        return Some([
            format!("the value decodes as {name} without its last byte, a line feed"),
            "give standard input the item's val bytes with no line feed behind them, as base64 -d writes them"
                .to_owned(),
        ]);
    }
    if let Some(spelled) = unbased(value).and_then(|bytes| opens(&bytes)) {
        return Some([
            format!("standard input holds base64 text, whose bytes open with the magic of {spelled}"),
            "pass the text through base64 -d ahead of the command, as the example of kestrike-record --help does"
                .to_owned(),
        ]);
    }
    if let Some(spelled) = unhexed(value).and_then(|bytes| opens(&bytes)) {
        return Some([
            format!("standard input holds hexadecimal text, whose bytes open with the magic of {spelled}"),
            "give standard input the bytes that base64 -d writes from the item's val, with no hexadecimal dump \
             between them and the command, as the example of kestrike-record --help does"
                .to_owned(),
        ]);
    }
    if let Some((other, held, held_form)) =
        (KINDS.iter()).find(|(other, _, _)| *other != magic && value.starts_with(*other))
    {
        return Some([
            format!(
                "the value opens with {}, the magic of {held}, and the key names {name}",
                String::from_utf8_lossy(*other)
            ),
            format!(
                "give the key of the item the value was read from, of the form {held_form}, where {form} was given"
            ),
        ]);
    }
    match (value, error) {
        ([_, _, _, _, high, low, ..], CodecError::Length | CodecError::Version) if value.starts_with(magic) => {
            Some([
                format!(
                    "the value opens with the magic of {name} and its format field reads {}; this build's decoder \
                     refuses a value of that format and {} bytes",
                    u16::from_be_bytes([*high, *low]),
                    value.len()
                ),
                "where a later build than this decoder's wrote the record, decode the value with that build's \
                 decoder; where none did, the value is cut or damaged: keep it as read and escalate it"
                    .to_owned(),
            ])
        }
        _ => None,
    }
}

/// `key` accepts exactly the spellings [`text`] writes. It returns `None` for signed or zero-padded numbers, a zero
/// shard, or a volume name outside the canonical grammar.
fn key(pk: &str) -> Option<Key> {
    let (kind, rest) = pk.split_once('#')?;
    let shard = |digits: &str| digits.parse().ok().and_then(Shard::new);
    let key = match kind {
        "shard" => Key::Shard(shard(rest)?),
        "volume" => Key::Volume(VolumeId::new(rest)?),
        "page" => {
            let (owner, page) = rest.split_once('#')?;
            Key::Page(shard(owner)?, page.parse().ok()?)
        }
        "standbys" => Key::Standbys(Zone(rest.parse().ok()?)),
        "replacement" => Key::Replacement(shard(rest)?),
        _ => return None,
    };
    (text(&key) == pk).then_some(key)
}

fn line(out: &mut String, name: &str, value: impl Display) {
    out.push_str(&format!("{name}: {value}\n"));
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn or_none<T>(value: Option<T>, shown: impl FnOnce(T) -> String) -> String {
    value.map_or_else(|| "none".to_owned(), shown)
}

/// A stored session or fence, as its number and, behind it, the words `generation` and `epoch` with the quotient
/// and the remainder of the number by 2^32: the `g` and the `a` of a session `g * 2^32 + a`, and the same two parts
/// of a page's fence that is no session. Zero, which is no session and no fence yet, prints alone.
fn parts(number: u64) -> String {
    match number {
        0 => "0".to_owned(),
        _ => format!(
            "{number} generation {} epoch {}",
            number >> 32,
            number & u64::from(u32::MAX)
        ),
    }
}

/// A layout `(M, K, S, N_max)` by its field names. `Layout` is packed, so each field is read by value.
fn layout(layout: Layout) -> String {
    let Layout {
        units,
        slots,
        slot_units,
        entries,
    } = layout;
    format!("units {units} slots {slots} slot_units {slot_units} entries {entries}")
}

fn reservation(key: ReservationKey) -> String {
    format!(
        "epoch {} incarnation {}",
        key.epoch().get(),
        key.incarnation().get()
    )
}

fn shard_lines(out: &mut String, record: &ShardRecord) {
    let ShardRecord {
        shard,
        generation,
        active,
        owner,
        attempts,
        spare,
        checkpoint,
        cut,
        pages,
        page_cap,
        namespace,
        ancestry,
        standby,
        reach,
        label,
        binding,
    } = *record;
    line(out, "shard", shard.get());
    line(out, "generation", generation.get());
    line(out, "active", active.as_str());
    line(out, "owner", owner.get());
    line(out, "attempts", attempts);
    let spare = or_none(spare, |(volume, host)| {
        format!("{} host {}", volume.as_str(), host.get())
    });
    line(out, "spare", spare);
    let checkpoint = or_none(checkpoint, |named| {
        let NamedCheckpoint {
            slot,
            session,
            capture,
            units,
        } = named;
        let session = parts(session);
        format!("slot {slot} session {session} capture {capture} units {units}")
    });
    line(out, "checkpoint", checkpoint);
    line(out, "cut", cut);
    line(out, "pages", pages);
    line(out, "page_cap", page_cap);
    line(out, "namespace", hex(&namespace.bytes()));
    let suffixes = ancestry.as_slice();
    line(out, "ancestry", suffixes.len());
    for &Suffix {
        session,
        start,
        certified,
        end,
    } in suffixes
    {
        let session = parts(session);
        let shown = format!("session {session} start {start} certified {certified} end {end}");
        line(out, "suffix", shown);
    }
    line(
        out,
        "standby",
        or_none(standby, |host| host.get().to_string()),
    );
    line(out, "reach", reach.word());
    let label = or_none(label, |Label { state, id }| {
        let state = match state {
            LabelState::Pending => "pending",
            LabelState::Committed => "committed",
        };
        format!("{state} format {}", hex(&id.bytes()))
    });
    line(out, "label", label);
    let binding = or_none(
        binding,
        |TenureBinding {
             instance,
             execution,
         }| {
            format!(
                "{} execution {}",
                instance.as_str(),
                hex(&execution.bytes())
            )
        },
    );
    line(out, "binding", binding);
}

fn pair_line(recorded: &RecordedPair) -> String {
    let RecordedPair {
        host,
        pair,
        attach,
        limits,
    } = *recorded;
    let Pair { exhid, key } = pair;
    let stated = limits.map_or_else(String::new, |limits| {
        let StatedLimits {
            slots,
            payload_units,
            reserve_units,
            chunk_len,
            encoding,
            largest_units,
            admitted,
        } = limits;
        let encoding = encoding.word();
        format!(
            " limits slots {slots} payload_units {payload_units} reserve_units {reserve_units} chunk_len \
             {chunk_len} encoding {encoding} largest_units {largest_units} admitted {admitted}"
        )
    });
    format!(
        "host {} exhid {} key {} attach {attach}{stated}",
        host.get(),
        hex(&exhid.bytes()),
        reservation(key)
    )
}

fn event_line(event: &AttachmentEvent) -> String {
    let AttachmentEvent {
        seq,
        kind,
        host,
        era,
        instance,
    } = *event;
    let kind = match kind {
        EventKind::Attach => "attach",
        EventKind::Detach => "detach",
        EventKind::Force => "force",
        EventKind::Ended => "ended",
        EventKind::Gone => "gone",
    };
    let instance = or_none(instance, |id| id.as_str().to_owned());
    format!(
        "seq {seq} {kind} host {} era {era} instance {instance}",
        host.get()
    )
}

fn volume_lines(out: &mut String, record: &VolumeRecord) {
    let VolumeRecord {
        volume,
        state,
        source,
        lineage,
        modification,
        layout: shape,
        next,
        forced,
        fence,
        pairs,
        events,
        shard,
    } = record;
    line(out, "volume", volume.as_str());
    let state = match state {
        VolumeState::Provisioning => "provisioning",
        VolumeState::Fresh => "fresh",
        VolumeState::Active => "active",
        VolumeState::Retired => "retired",
        VolumeState::Deleted => "deleted",
    };
    line(out, "state", state);
    let source = match source {
        CreationSource::Provisioned => "provisioned",
        CreationSource::Foreign => "foreign",
    };
    line(out, "source", source);
    let lineage = match lineage {
        Lineage::None => "none",
        Lineage::Snapshot => "snapshot",
        Lineage::Clone => "clone",
    };
    line(out, "lineage", lineage);
    let modification = match modification {
        None => "none",
        Some(Modification::InProgress) => "in-progress",
        Some(Modification::Completed) => "completed",
    };
    line(out, "modification", modification);
    line(out, "layout", layout(*shape));
    line(out, "next", next);
    line(out, "forced", forced);
    line(out, "fence", parts(*fence));
    line(
        out,
        "shard",
        or_none(*shard, |shard| shard.get().to_string()),
    );
    line(out, "pairs", pairs.len());
    for recorded in pairs {
        line(out, "pair", pair_line(recorded));
    }
    line(out, "events", events.len());
    for event in events {
        line(out, "event", event_line(event));
    }
}

/// The page's fields behind the `format:` line of [`decoded`], which reports the page's format from its bytes.
fn page_lines(out: &mut String, page: &CoveragePage) {
    let CoveragePage {
        fence,
        saturated,
        entries,
        format: _,
    } = page;
    line(out, "fence", parts(*fence));
    line(out, "saturated", saturated);
    line(out, "entries", format!("{} bytes", entries.len()));
    for chunk in entries.chunks(BYTES_PER_LINE) {
        line(out, "bytes", hex(chunk));
    }
}

fn census_lines(out: &mut String, census: &Census) {
    line(out, "zone", census.zone().0);
    line(out, "slots", census.len());
    for (shard, Entry { target, host }) in census.entries() {
        let Target {
            generation,
            owner,
            attempts,
        } = target;
        let shown = format!(
            "shard {} generation {} owner {} attempts {attempts} host {}",
            shard.get(),
            generation.get(),
            owner.get(),
            host.get()
        );
        line(out, "slot", shown);
    }
}

fn receipt_lines(out: &mut String, receipt: &Receipt) {
    let Receipt {
        request,
        layout: shape,
        attempt,
        phase,
        held,
        released,
        fence,
        judged,
        cause,
    } = receipt;
    let Request {
        namespace,
        shard,
        generation,
    } = *request;
    line(out, "shard", shard.get());
    line(out, "generation", generation.get());
    line(out, "namespace", hex(&namespace.bytes()));
    line(out, "layout", layout(*shape));
    line(out, "attempt", attempt);
    let phase = match phase {
        Phase::Open => "open".to_owned(),
        Phase::Issued => "issued".to_owned(),
        Phase::Created(volume) => format!("created {}", volume.as_str()),
    };
    line(out, "phase", phase);
    line(out, "held", held);
    line(out, "released", released);
    let fence = or_none(*fence, |mark| {
        let FenceMark {
            volume,
            streak,
            origin_us,
        } = mark;
        format!(
            "volume {} streak {streak} origin_us {origin_us}",
            volume.as_str()
        )
    });
    line(out, "fence", fence);
    let judged = or_none(*judged, |tenure| {
        let JudgedTenure {
            owner,
            attempts,
            committed,
        } = tenure;
        let label = match committed {
            true => "committed",
            false => "uncommitted",
        };
        format!("owner {} attempts {attempts} label {label}", owner.get())
    });
    line(out, "judged", judged);
    let cause = match *cause {
        Cause::Loss => "loss".to_owned(),
        Cause::OwnerLostUnfenced {
            owner,
            attempts,
            run,
        } => format!(
            "owner-lost-unfenced owner {} attempts {attempts} run {run}",
            owner.get()
        ),
    };
    line(out, "cause", cause);
    line(out, "token", receipt.token());
}

fn named(wanted: &Key, own: Key) -> Result<(), Refused> {
    match own == *wanted {
        true => Ok(()),
        false => Err(Refused::Names(own)),
    }
}

/// `decoded` returns the formatted fields for `key`, behind a `format:` line that reports the big-endian version in
/// `value[4..6]`, only after the record's decoder accepts `value` and, except for a coverage page, the record names
/// `key`.
fn decoded(key: &Key, value: &[u8]) -> Result<String, Refused> {
    let [_, _, _, _, high, low, ..] = *value else {
        return Err(Refused::Codec(CodecError::Length));
    };
    let mut out = String::new();
    line(&mut out, "format", u16::from_be_bytes([high, low]));
    let codec = Refused::Codec;
    match *key {
        Key::Shard(_) => {
            let record = ShardRecord::decode(value).map_err(codec)?;
            named(key, Key::Shard(record.shard))?;
            shard_lines(&mut out, &record);
        }
        Key::Volume(_) => {
            let record = VolumeRecord::decode(value).map_err(codec)?;
            named(key, Key::Volume(record.volume))?;
            volume_lines(&mut out, &record);
        }
        Key::Page(..) => page_lines(&mut out, &CoveragePage::decode(value).map_err(codec)?),
        Key::Standbys(_) => {
            let census = Census::decode(value).map_err(codec)?;
            named(key, Key::Standbys(census.zone()))?;
            census_lines(&mut out, &census);
        }
        Key::Replacement(_) => {
            let receipt = Receipt::decode(value).map_err(codec)?;
            named(key, Key::Replacement(receipt.request.shard))?;
            receipt_lines(&mut out, &receipt);
        }
    }
    Ok(out)
}

fn refused(status: u8, message: &str) -> ExitCode {
    let _ = writeln!(io::stderr().lock(), "kestrike-record: {message}");
    ExitCode::from(status)
}

fn usage(cause: &str) -> ExitCode {
    refused(2, &format!("{cause}\n{USAGE}"))
}

/// Writes `text` to a duplicate of descriptor 1, whose `File::write_all` returns the descriptor's write
/// error, as `EBADF` for a read-only output.
fn put(text: &str) -> io::Result<()> {
    io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .and_then(|descriptor| File::from(descriptor).write_all(text.as_bytes()))
}

fn written(text: &str) -> ExitCode {
    match put(text) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => usage(&format!("writing standard output: {error}")),
    }
}

/// The most bytes of a capture that `builds` reads.
const CAPTURE_LIMIT: u64 = 64 << 20;

/// `kestrike-record builds`: prints the list that the capture on standard input gives. The sets go out
/// first and whole, so a list whose sets standard output refused ends 2 with no verdict; each line of
/// standard error is attempted and leaves the status as the verdict gives it, 0 for `whole` and 1 else.
fn builds() -> ExitCode {
    let mut text = String::new();
    let read = io::stdin()
        .lock()
        .take(CAPTURE_LIMIT + 1)
        .read_to_string(&mut text);
    match read.map(|read| read as u64 > CAPTURE_LIMIT) {
        Ok(false) => {}
        Ok(true) => {
            return usage(&format!(
                "standard input holds more than {CAPTURE_LIMIT} bytes"
            ));
        }
        Err(error) => return usage(&format!("reading standard input: {error}")),
    }
    let listed = capture::list(&text);
    if let Err(error) = put(&listed.sets) {
        return usage(&format!("writing standard output: {error}"));
    }
    let mut errors = io::stderr().lock();
    for line in &listed.lines {
        let _ = writeln!(errors, "kestrike-record: {line}");
    }
    ExitCode::from(u8::from(!listed.whole))
}

fn input(reader: impl Read) -> Result<Vec<u8>, String> {
    let mut value = Vec::new();
    let limit = ITEM_LIMIT as u64 + 1;
    reader
        .take(limit)
        .read_to_end(&mut value)
        .map_err(|error| format!("reading standard input: {error}"))?;
    match value.len() {
        0 => Err("standard input holds no byte".to_owned()),
        len if len > ITEM_LIMIT => Err(format!(
            "standard input holds more than {ITEM_LIMIT} bytes, the store's item limit"
        )),
        _ => Ok(value),
    }
}

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    if version::asked(&words) {
        return ExitCode::from(version::answer("kestrike-record", REVISION, &FORMATS));
    }
    // With `SIGXFSZ` ignored ahead of the first write, a write past the file size limit returns `EFBIG`, which
    // `written` reports as exit 2.
    if kestrike::soak::limits_as_errors().is_err() {
        return ExitCode::from(2);
    }
    let mut args = words.into_iter().peekable();
    // The words `format-set` and `builds` stand as the first argument and are no key of a store record.
    match args.peek().and_then(|first| first.to_str()) {
        Some("format-set") => {
            args.next();
            match args.next() {
                None => ExitCode::from(kestrike::failover::rollout::print::word("kestrike-record")),
                Some(_) => usage("format-set takes no argument"),
            }
        }
        Some("builds") => {
            args.next();
            match args.next() {
                None => builds(),
                Some(_) => usage("builds takes no argument"),
            }
        }
        _ => keyed(args),
    }
}

/// Reads `args`, the command line behind the program's name, as one key, and prints the record that standard
/// input holds under it; `--help` and `-h` in the key's place print the help text.
fn keyed(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let (Some(first), None) = (args.next(), args.next()) else {
        return usage("give one key");
    };
    if first == "--help" || first == "-h" {
        return written(HELP);
    }
    let Some(pk) = first.to_str() else {
        return usage(&format!("the key {first:?} is not UTF-8"));
    };
    let Some(key) = key(pk) else {
        return usage(&format!("{pk:?} is no key of a store record"));
    };
    let value = match input(io::stdin().lock()) {
        Ok(value) => value,
        Err(cause) => return usage(&cause),
    };
    match decoded(&key, &value) {
        Ok(lines) => written(&format!("key: {pk}\n{lines}")),
        Err(Refused::Names(own)) => refused(
            1,
            &format!("the value is the record of {}, not of {pk}", text(&own)),
        ),
        Err(Refused::Codec(error)) => {
            let status = refused(
                1,
                &format!(
                    "the {} bytes do not decode as the record of {pk}: {error:?}",
                    value.len()
                ),
            );
            if let Some([cause, remedy]) = slip(&key, &value, error) {
                let _ = writeln!(
                    io::stderr().lock(),
                    "kestrike-record: cause: {cause}\nkestrike-record: remedy: {remedy}"
                );
            }
            status
        }
    }
}

#[cfg(test)]
mod tests {
    use kestrike::failover::records::{Host, Namespace};
    use kestrike::net::ownership::ShardGeneration;

    use super::*;

    fn shard(value: u32) -> Shard {
        Shard::new(value).unwrap()
    }

    #[test]
    fn the_formats_hold_the_record_of_every_key_kind_and_the_era_of_a_volume_record_s_events() {
        let keys = [
            Key::Shard(shard(7)),
            Key::Volume(VolumeId::new("vol-0123456789abcdef0").unwrap()),
            Key::Page(shard(7), 0),
            Key::Standbys(Zone(0)),
            Key::Replacement(shard(1)),
        ];
        assert_eq!(keys.len(), KINDS.len());
        let mut read: Vec<Format> = (keys.iter())
            .map(|key| match key {
                Key::Shard(_) => Family::ShardRecord,
                Key::Volume(_) => Family::VolumeRecord,
                Key::Page(..) => Family::CoveragePage,
                Key::Standbys(_) => Family::Census,
                Key::Replacement(_) => Family::Receipt,
            })
            .map(|family| Format::Family(family, Access::Reads))
            .collect();
        read.push(Format::Family(Family::AttachmentEra, Access::Reads));
        assert_eq!(FORMATS.to_vec(), read);
        let kinds: Vec<&[u8; 4]> = keys.iter().map(|key| kind(key).0).collect();
        assert_eq!(kinds, KINDS.map(|(magic, _, _)| magic));
    }

    #[test]
    fn a_key_reads_back_from_the_text_the_store_writes() {
        let keys = [
            Key::Shard(shard(7)),
            Key::Volume(VolumeId::new("vol-0123456789abcdef0").unwrap()),
            Key::Page(shard(7), 0),
            Key::Page(shard(u32::MAX), u16::MAX),
            Key::Standbys(Zone(0)),
            Key::Standbys(Zone(u16::MAX)),
            Key::Replacement(shard(1)),
        ];
        for wanted in keys {
            assert_eq!(key(&text(&wanted)), Some(wanted), "{}", text(&wanted));
        }
    }

    #[test]
    fn another_spelling_of_a_key_reads_none() {
        let texts = [
            "shard#07",
            "shard#+7",
            "shard# 7",
            "shard#0",
            "shard#",
            "shard#4294967296",
            "shard#7#1",
            "Shard#7",
            "volume#vol-0A",
            "volume#vol-",
            "volume#vol-0a#",
            "page#7",
            "page#7#01",
            "page#7#65536",
            "page#0#1",
            "standbys#65536",
            "standbys#-1",
            "replacement#07",
            "census#3",
            "7",
            "",
        ];
        for pk in texts {
            assert_eq!(key(pk), None, "{pk:?}");
        }
    }

    fn printed(write: impl FnOnce(&mut String)) -> String {
        let mut out = String::new();
        write(&mut out);
        out
    }

    fn assert_line(out: &str, wanted: &str) {
        let name = &wanted[..=wanted.find(':').unwrap()];
        let held: Vec<&str> = out.lines().filter(|line| line.starts_with(name)).collect();
        assert_eq!(held, [wanted], "{out}");
    }

    #[test]
    fn input_stops_reading_one_byte_past_the_item_limit() {
        let mut over = io::Cursor::new(vec![0; ITEM_LIMIT + 2]);
        assert!(input(&mut over).is_err());
        assert_eq!(over.position(), ITEM_LIMIT as u64 + 1);
        let mut exact = io::Cursor::new(vec![0; ITEM_LIMIT]);
        assert_eq!(input(&mut exact).map(|value| value.len()), Ok(ITEM_LIMIT));
    }

    #[test]
    fn each_volume_state_source_lineage_and_modification_prints_its_word() {
        let base = VolumeRecord {
            volume: VolumeId::new("vol-0a").unwrap(),
            state: VolumeState::Active,
            source: CreationSource::Provisioned,
            lineage: Lineage::None,
            modification: None,
            layout: Layout {
                units: 64,
                slots: 4,
                slot_units: 3,
                entries: 65,
            },
            next: 0,
            forced: false,
            fence: 0,
            pairs: Vec::new(),
            events: Vec::new(),
            shard: None,
        };
        let with = |change: fn(&mut VolumeRecord)| {
            let mut record = base.clone();
            change(&mut record);
            record
        };
        let cases: [(VolumeRecord, &str); 16] = [
            (
                with(|r| r.state = VolumeState::Provisioning),
                "state: provisioning",
            ),
            (with(|r| r.state = VolumeState::Fresh), "state: fresh"),
            (with(|r| r.state = VolumeState::Active), "state: active"),
            (with(|r| r.state = VolumeState::Retired), "state: retired"),
            (with(|r| r.state = VolumeState::Deleted), "state: deleted"),
            (
                with(|r| r.source = CreationSource::Provisioned),
                "source: provisioned",
            ),
            (
                with(|r| r.source = CreationSource::Foreign),
                "source: foreign",
            ),
            (with(|r| r.lineage = Lineage::None), "lineage: none"),
            (with(|r| r.lineage = Lineage::Snapshot), "lineage: snapshot"),
            (with(|r| r.lineage = Lineage::Clone), "lineage: clone"),
            (with(|r| r.modification = None), "modification: none"),
            (
                with(|r| r.modification = Some(Modification::InProgress)),
                "modification: in-progress",
            ),
            (
                with(|r| r.modification = Some(Modification::Completed)),
                "modification: completed",
            ),
            (with(|r| r.forced = true), "forced: true"),
            (with(|r| r.shard = None), "shard: none"),
            (with(|r| r.shard = Shard::new(7)), "shard: 7"),
        ];
        for (record, wanted) in cases {
            assert_line(&printed(|out| volume_lines(out, &record)), wanted);
        }
    }

    #[test]
    fn each_event_kind_prints_its_word() {
        let kinds = [
            (EventKind::Attach, "attach"),
            (EventKind::Detach, "detach"),
            (EventKind::Force, "force"),
            (EventKind::Ended, "ended"),
            (EventKind::Gone, "gone"),
        ];
        for (kind, word) in kinds {
            let event = AttachmentEvent {
                seq: 3,
                kind,
                host: Host::new(12).unwrap(),
                era: 2,
                instance: None,
            };
            assert_eq!(
                event_line(&event),
                format!("seq 3 {word} host 12 era 2 instance none")
            );
        }
    }

    #[test]
    fn each_receipt_phase_prints_its_word() {
        let phases = [
            (Phase::Open, "phase: open", false, false),
            (Phase::Issued, "phase: issued", false, true),
            (
                Phase::Created(VolumeId::new("vol-0c").unwrap()),
                "phase: created vol-0c",
                true,
                false,
            ),
        ];
        let exit = Cause::OwnerLostUnfenced {
            owner: Host::new(9).unwrap(),
            attempts: 1,
            run: 2,
        };
        for (phase, wanted, held, released) in phases {
            let receipt = Receipt {
                request: Request {
                    namespace: Namespace::new([7; 16]).unwrap(),
                    shard: shard(7),
                    generation: ShardGeneration::new(4).unwrap(),
                },
                layout: Layout {
                    units: 64,
                    slots: 4,
                    slot_units: 3,
                    entries: 65,
                },
                attempt: 2,
                phase,
                held,
                released,
                fence: held.then(|| FenceMark {
                    volume: VolumeId::new("vol-0a").unwrap(),
                    streak: 3,
                    origin_us: 41,
                }),
                judged: (!held).then(|| JudgedTenure {
                    owner: Host::new(11).unwrap(),
                    attempts: u32::from(released),
                    committed: released,
                }),
                cause: match held {
                    true => exit,
                    false => Cause::Loss,
                },
            };
            let out = printed(|out| receipt_lines(out, &receipt));
            let (fence, cause) = match held {
                true => (
                    "fence: volume vol-0a streak 3 origin_us 41",
                    "cause: owner-lost-unfenced owner 9 attempts 1 run 2",
                ),
                false => ("fence: none", "cause: loss"),
            };
            let judged = match (held, released) {
                (true, _) => "judged: none",
                (false, true) => "judged: owner 11 attempts 1 label committed",
                (false, false) => "judged: owner 11 attempts 0 label uncommitted",
            };
            assert_line(&out, fence);
            assert_line(&out, judged);
            assert_line(&out, cause);
            assert_line(&out, wanted);
            assert_line(&out, &format!("held: {held}"));
            assert_line(&out, &format!("released: {released}"));
            assert_line(&out, "layout: units 64 slots 4 slot_units 3 entries 65");
        }
    }

    #[test]
    fn a_page_prints_its_entry_bytes_32_a_line() {
        let page = CoveragePage {
            fence: 5,
            saturated: true,
            entries: (0..70).collect(),
            ..CoveragePage::default()
        };
        let mut lines = String::new();
        page_lines(&mut lines, &page);
        let bytes: Vec<&str> = lines
            .lines()
            .filter_map(|line| line.strip_prefix("bytes: "))
            .collect();
        assert_eq!(
            bytes.iter().map(|hex| hex.len()).collect::<Vec<_>>(),
            [64, 64, 12]
        );
        assert_eq!(bytes[2], "404142434445");
        assert!(
            lines
                .starts_with("fence: 5 generation 0 epoch 5\nsaturated: true\nentries: 70 bytes\n"),
            "{lines}"
        );
    }

    #[test]
    fn base64_text_reads_back_and_other_text_reads_none() {
        assert_eq!(unbased(b"U0hSRA=="), Some(b"SHRD".to_vec()));
        assert_eq!(unbased(b"U0hSRAA=\n"), Some(b"SHRD\0".to_vec()));
        assert_eq!(unbased(b"U0hSRAAA"), Some(b"SHRD\0\0".to_vec()));
        assert_eq!(unbased(b"+/+/"), Some(vec![0xfb, 0xff, 0xbf]));
        let lines = [&[b'A'; 76][..], b"\nAQI="].concat();
        let joined = [&[0; 57][..], &[1, 2]].concat();
        assert_eq!(unbased(&lines), Some(joined));
        let refused: [&[u8]; 9] = [
            b"",
            b"\n",
            b"U0hSR",
            b"U0hS=A==",
            b"U0==U0hS",
            b"U===",
            b"U0h*",
            b"U0hS\n\n",
            b"U0hS\r\n",
        ];
        for text in refused {
            assert_eq!(unbased(text), None, "{text:?}");
        }
    }

    #[test]
    fn hexadecimal_text_reads_back_and_other_text_reads_none() {
        assert_eq!(unhexed(b"53485244"), Some(b"SHRD".to_vec()));
        assert_eq!(unhexed(b"564f4C52\n"), Some(b"VOLR".to_vec()));
        assert_eq!(unhexed(b"00ff"), Some(vec![0x00, 0xff]));
        let refused: [&[u8]; 8] = [
            b"",
            b"\n",
            b"534",
            b"53 4",
            b"5348\n\n",
            b"0x53",
            b"+3",
            b"5g",
        ];
        for text in refused {
            assert_eq!(unhexed(text), None, "{text:?}");
        }
    }
}
