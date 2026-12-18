//! `kestrike-record <key>` decodes the bytes of one store item's `val`, read from standard input, as the record its
//! key names, and prints the record's fields, one a line. `--help` prints `crates/kestrike/help/kestrike-record.txt`.
//!
//! It prints a value only after the record's own decoder accepts it (`Record::decode` of the shard record, the volume
//! record, the coverage page, the census and the replacement receipt), and only where the record names the key's
//! shard, volume or zone. For a coverage page, the key selects the decoder alone.

use std::fmt::Display;
use std::io::{self, Read, Write};
use std::process::ExitCode;

use kestrike::failover::evidence::Pair;
use kestrike::failover::identity::Key as ReservationKey;
use kestrike::failover::loss::{Phase, Receipt, Request};
use kestrike::failover::records::{
    AttachmentEvent, CodecError, CoveragePage, CreationSource, EventKind, Label, LabelState,
    Layout, Lineage, Modification, NamedCheckpoint, Reach, Record, RecordedPair, ShardRecord,
    Suffix, TenureBinding, VolumeId, VolumeRecord, VolumeState,
};
use kestrike::failover::retire::Target;
use kestrike::failover::standbys::{Census, Entry, Zone};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::dynamo::text;
use kestrike::storage::store::{ITEM_LIMIT, Key};

const HELP: &str = include_str!("../../help/kestrike-record.txt");

const USAGE: &str = "usage: kestrike-record <key> < value, where <key> is shard#<shard>, volume#<volume id>, \
                     page#<shard>#<page>, standbys#<zone> or replacement#<shard> and standard input holds the \
                     item's val bytes; kestrike-record --help prints the help";

/// The entry bytes of a coverage page that one `bytes` line prints.
const BYTES_PER_LINE: usize = 32;

#[derive(Debug)]
enum Refused {
    Codec(CodecError),
    /// The decoded record's own key, whose shard, volume or zone differs from the given key's.
    Names(Key),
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
        let shown = format!("session {session} start {start} certified {certified} end {end}");
        line(out, "suffix", shown);
    }
    line(
        out,
        "standby",
        or_none(standby, |host| host.get().to_string()),
    );
    let reach = match reach {
        Reach::Shared => "shared",
        Reach::Instance => "instance",
        Reach::Attached => "attached",
    };
    line(out, "reach", reach);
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
    let RecordedPair { host, pair, attach } = *recorded;
    let Pair { exhid, key } = pair;
    format!(
        "host {} exhid {} key {} attach {attach}",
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
    line(out, "fence", fence);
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

fn page_lines(out: &mut String, page: &CoveragePage) {
    let CoveragePage {
        fence,
        saturated,
        entries,
    } = page;
    line(out, "fence", fence);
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

fn written(text: &str) -> ExitCode {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => usage(&format!("writing standard output: {error}")),
    }
}

fn input() -> Result<Vec<u8>, String> {
    let mut value = Vec::new();
    let limit = ITEM_LIMIT as u64 + 1;
    io::stdin()
        .lock()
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
    let mut args = std::env::args_os().skip(1);
    let (Some(first), None) = (args.next(), args.next()) else {
        return usage("give one key");
    };
    if first == "--help" || first == "-h" {
        return written(HELP);
    }
    let Some(pk) = first.to_str() else {
        return usage(&format!("the key {} is not UTF-8", first.display()));
    };
    let Some(key) = key(pk) else {
        return usage(&format!("{pk:?} is no key of a store record"));
    };
    let value = match input() {
        Ok(value) => value,
        Err(cause) => return usage(&cause),
    };
    match decoded(&key, &value) {
        Ok(lines) => written(&format!("key: {pk}\n{lines}")),
        Err(Refused::Names(own)) => refused(
            1,
            &format!("the value is the record of {}, not of {pk}", text(&own)),
        ),
        Err(Refused::Codec(error)) => refused(
            1,
            &format!(
                "the {} bytes do not decode as the record of {pk}: {error:?}",
                value.len()
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::num::{NonZeroU16, NonZeroU32};

    use kestrike::failover::records::{Ancestry, Host, LABEL_ID, Namespace, SHARD_MAX};
    use kestrike::net::ownership::ShardGeneration;

    use super::*;

    fn shard(value: u32) -> Shard {
        Shard::new(value).unwrap()
    }

    fn shard_record(standby: Option<Host>) -> ShardRecord {
        ShardRecord {
            shard: shard(7),
            generation: ShardGeneration::new(3).unwrap(),
            active: VolumeId::new("vol-0a").unwrap(),
            owner: Host::new(11).unwrap(),
            attempts: 4,
            spare: None,
            checkpoint: None,
            cut: 0,
            pages: NonZeroU16::new(2).unwrap(),
            page_cap: NonZeroU32::new(4096).unwrap(),
            namespace: Namespace::new([7; 16]).unwrap(),
            ancestry: Ancestry::default(),
            standby,
            reach: Reach::Shared,
            label: None,
            binding: None,
        }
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
        assert!(
            out.lines().any(|line| line == wanted),
            "{wanted:?} in {out}"
        );
    }

    #[test]
    fn each_reach_and_label_state_prints_the_word_the_runbooks_read() {
        let reaches = [
            (Reach::Shared, "reach: shared"),
            (Reach::Instance, "reach: instance"),
            (Reach::Attached, "reach: attached"),
        ];
        for (reach, wanted) in reaches {
            let record = ShardRecord {
                reach,
                ..shard_record(None)
            };
            assert_line(&printed(|out| shard_lines(out, &record)), wanted);
        }
        let id = "11".repeat(LABEL_ID);
        for (state, word) in [(1, "pending"), (2, "committed")] {
            let single = ShardRecord {
                reach: Reach::Instance,
                ..shard_record(None)
            };
            let mut value = single.encode();
            let at = SHARD_MAX + 1;
            value[at] = state;
            value[at + 1..at + 1 + LABEL_ID].fill(0x11);
            let record = ShardRecord::decode(&value).unwrap();
            let out = printed(|out| shard_lines(out, &record));
            assert_line(&out, &format!("label: {word} format {id}"));
        }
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
                slots: 3,
                slot_units: 3,
                entries: 64,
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
            (Phase::Open, "phase: open"),
            (Phase::Issued, "phase: issued"),
            (
                Phase::Created(VolumeId::new("vol-0c").unwrap()),
                "phase: created vol-0c",
            ),
        ];
        for (phase, wanted) in phases {
            let receipt = Receipt {
                request: Request {
                    namespace: Namespace::new([7; 16]).unwrap(),
                    shard: shard(7),
                    generation: ShardGeneration::new(4).unwrap(),
                },
                layout: Layout {
                    units: 64,
                    slots: 3,
                    slot_units: 3,
                    entries: 64,
                },
                attempt: 2,
                phase,
                held: false,
                released: true,
            };
            assert_line(&printed(|out| receipt_lines(out, &receipt)), wanted);
        }
    }

    #[test]
    fn a_page_prints_its_entry_bytes_32_a_line() {
        let page = CoveragePage {
            fence: 5,
            saturated: true,
            entries: (0..70).collect(),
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
            lines.starts_with("fence: 5\nsaturated: true\nentries: 70 bytes\n"),
            "{lines}"
        );
    }
}
