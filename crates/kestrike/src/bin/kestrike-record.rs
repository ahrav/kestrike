#![doc = include_str!("kestrike-record.md")]

use std::fmt::Debug;
use std::io::{self, Read, Write};
use std::process::ExitCode;

use kestrike::failover::loss::{Phase, Receipt};
use kestrike::failover::records::{
    CodecError, CoveragePage, Layout, Record, ShardRecord, VolumeId, VolumeRecord,
};
use kestrike::failover::standbys::{Census, Zone};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::dynamo::text;
use kestrike::storage::store::{ITEM_LIMIT, Key};

/// The text `--help` prints: the module's own comment.
const HELP: &str = include_str!("kestrike-record.md");

fn usage(message: &str) -> ExitCode {
    eprintln!(
        "kestrike-record: {message}; give one key, as shard#<shard>, volume#<volume id>, page#<shard>#<page>, standbys#<zone number> or replacement#<shard>, and the record's bytes on standard input"
    );
    ExitCode::from(2)
}

/// The key whose item `pk` is `pk`, or `None` for a text no key prints: an
/// unknown kind, a number outside its type, or a spelling other than the
/// one [`text`] writes, as a leading zero.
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

/// Why a value is not the record its key names.
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    /// The decoder of the key's kind refused the value.
    Codec(CodecError),
    /// The value decodes and names another shard, volume or zone: what the
    /// record names, as a key of the same kind prints it.
    Names(String),
}

/// Refuses a record that names another shard, volume or zone than `wanted`:
/// `named` is the key of `wanted`'s kind that the record's own name gives.
fn held(wanted: &Key, named: Key) -> Result<(), Refused> {
    if named == *wanted {
        Ok(())
    } else {
        Err(Refused::Names(text(&named)))
    }
}

/// The lines of a record in its decoder's own form, for the kinds that
/// have no lines of their own: a volume record and a coverage page.
fn fields(record: &impl Debug) -> String {
    format!("{record:#?}\n")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `value` in its one-line form, or `none`.
fn or_none<T: Debug>(value: Option<&T>) -> String {
    value.map_or_else(|| "none".to_owned(), |value| format!("{value:?}"))
}

/// The lines of a shard record: each field under its name in the record's
/// type, with the letter the runbooks call it by beside the generation and
/// the attempt counter, a volume by its ID, a host by its number, the
/// namespace in hexadecimal and one line for each suffix of the ancestry.
fn shard_lines(record: &ShardRecord) -> String {
    let spare = record.spare.map_or_else(
        || "none".to_owned(),
        |(volume, host)| format!("{} on host {}", volume.as_str(), host.get()),
    );
    let checkpoint = record.checkpoint.map_or_else(
        || "none".to_owned(),
        |named| {
            format!(
                "slot {} session {} capture {} units {}",
                named.slot, named.session, named.capture, named.units
            )
        },
    );
    let standby = record
        .standby
        .map_or_else(|| "none".to_owned(), |host| host.get().to_string());
    let suffixes = record.ancestry.as_slice();
    let mut lines = format!(
        "shard: {}\ngeneration (g): {}\nactive: {}\nowner: {}\nattempts (E): {}\nspare: {spare}\n\
         checkpoint: {checkpoint}\ncut: {}\npages: {}\npage_cap: {}\nnamespace: {}\n\
         ancestry: {} suffixes\n",
        record.shard.get(),
        record.generation.get(),
        record.active.as_str(),
        record.owner.get(),
        record.attempts,
        record.cut,
        record.pages,
        record.page_cap,
        hex(&record.namespace.bytes()),
        suffixes.len(),
    );
    for suffix in suffixes {
        lines.push_str(&format!(
            "suffix: session {} start {} certified {} end {}\n",
            suffix.session, suffix.start, suffix.certified, suffix.end
        ));
    }
    lines.push_str(&format!(
        "standby: {standby}\nreach: {:?}\nlabel: {}\nbinding: {}\n",
        record.reach,
        or_none(record.label.as_ref()),
        or_none(record.binding.as_ref()),
    ));
    lines
}

/// The lines of a replacement receipt: its request, its layout, its
/// attempt and phase with a created volume by its ID, its hold, and the
/// create request's token.
fn receipt_lines(receipt: &Receipt) -> String {
    let request = &receipt.request;
    // The layout is a packed type: its fields are read by value.
    let Layout {
        units,
        slots,
        slot_units,
        entries,
    } = receipt.layout;
    let phase = match receipt.phase {
        Phase::Open => "Open".to_owned(),
        Phase::Issued => "Issued".to_owned(),
        Phase::Created(volume) => format!("Created {}", volume.as_str()),
    };
    format!(
        "shard: {}\ngeneration (g): {}\nnamespace: {}\n\
         layout: units {units} slots {slots} slot_units {slot_units} entries {entries}\n\
         attempt: {}\nphase: {phase}\nheld: {}\nreleased: {}\ntoken: {}\n",
        request.shard.get(),
        request.generation.get(),
        hex(&request.namespace.bytes()),
        receipt.attempt,
        receipt.held,
        receipt.released,
        receipt.token(),
    )
}

/// The printed form of the record that `value` encodes under `key`.
fn decoded(key: &Key, value: &[u8]) -> Result<String, Refused> {
    let codec = Refused::Codec;
    match *key {
        Key::Shard(_) => {
            let record = ShardRecord::decode(value).map_err(codec)?;
            held(key, Key::Shard(record.shard)).map(|()| shard_lines(&record))
        }
        Key::Volume(_) => {
            let record = VolumeRecord::decode(value).map_err(codec)?;
            held(key, Key::Volume(record.volume)).map(|()| fields(&record))
        }
        // A coverage page holds no shard and no page number of its own.
        Key::Page(..) => (CoveragePage::decode(value).map_err(codec)).map(|page| fields(&page)),
        Key::Standbys(_) => {
            let census = Census::decode(value).map_err(codec)?;
            held(key, Key::Standbys(census.zone()))?;
            let mut lines = format!("zone: {}\nentries: {}\n", census.zone().0, census.len());
            for (shard, entry) in census.entries() {
                lines.push_str(&format!("shard {}: {entry:?}\n", shard.get()));
            }
            Ok(lines)
        }
        Key::Replacement(_) => {
            let receipt = Receipt::decode(value).map_err(codec)?;
            held(key, Key::Replacement(receipt.request.shard)).map(|()| receipt_lines(&receipt))
        }
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(first), None) = (args.next(), args.next()) else {
        return usage("one argument is required");
    };
    if first == "--help" || first == "-h" {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let Some(pk) = first.to_str() else {
        return usage("the key needs UTF-8");
    };
    let Some(key) = key(pk) else {
        return usage(&format!("{pk:?} is no key of a store record"));
    };
    // One byte past the limit tells a longer input from one of the limit's size.
    let mut value = Vec::new();
    let limit = u64::try_from(ITEM_LIMIT).map_or(u64::MAX, |limit| limit.saturating_add(1));
    if let Err(error) = io::stdin().lock().take(limit).read_to_end(&mut value) {
        eprintln!("kestrike-record: reading standard input: {error}");
        return ExitCode::from(2);
    }
    if value.is_empty() {
        return usage("standard input holds no byte");
    }
    if value.len() > ITEM_LIMIT {
        return usage(&format!(
            "standard input holds more than {ITEM_LIMIT} bytes"
        ));
    }
    let lines = match decoded(&key, &value) {
        Ok(lines) => lines,
        Err(Refused::Codec(error)) => {
            eprintln!(
                "kestrike-record: the {} bytes do not decode as the record of {pk}: {error:?}",
                value.len()
            );
            return ExitCode::FAILURE;
        }
        Err(Refused::Names(named)) => {
            eprintln!("kestrike-record: the value is the record of {named}, not of {pk}");
            return ExitCode::FAILURE;
        }
    };
    let mut out = io::stdout().lock();
    match write!(out, "key: {pk}\n{lines}").and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrike-record: writing the record: {error}");
            ExitCode::from(2)
        }
    }
}
