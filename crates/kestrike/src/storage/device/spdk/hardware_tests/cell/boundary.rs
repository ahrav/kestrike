//! `check` reads the takeover boundary from `cell-boundary.<ordinal>` and passes it to the rules.

use serde_json::Value;

use super::exercise::{CAUSE_LIMIT, Exercise, GATED_SUCCESSOR, opening, ordinals};
use super::inputs::{Base, Reader};
use super::ledger::Ledger;
use super::ops::{Op, Outcome};
use super::owner::Opened;
use super::rules::{Boundary, Cell, Composition, Event, Opening, Stood, Store, Takeover, Tenure};
use super::state;

pub(crate) const BOUNDARY: &str = "BOUNDARY";
pub(crate) const INVALIDATED: &str = "INVALIDATED";
/// The successor opens a copy of the former's store. The harness detaches the former and reads the listings. Each store has one writer at a time.
pub(crate) const LIMITS: [&str; 6] = [
    "store-carried",
    "zone-loop-played",
    "one-store-writer",
    "no-invalidation-asked",
    "no-write-ruled-out",
    "ended-former-unasked",
];
/// In a refused record, `store-copied` identifies the copied store, `provider-answer-stated` marks the provider response as caller-reported, and `volume-record-laid` records placement of the volume record.
pub(crate) const REFUSED_LIMITS: [&str; 3] = [
    "store-copied",
    "provider-answer-stated",
    "volume-record-laid",
];
/// The successor opens a copy of the former's store while the former serves up to the fence. `mark-made` identifies the harness mark where takeover began. `no-detach` records that the former stayed attached at that mark. `no-common-clock` records that ledger length orders events across hosts.
pub(crate) const PREEMPT_LIMITS: [&str; 8] = [
    "store-carried",
    "one-store-writer",
    "no-invalidation-asked",
    "no-write-ruled-out",
    "ended-former-unasked",
    "mark-made",
    "no-detach",
    "no-common-clock",
];
/// `APART` maps each takeover form's `excluded_by` value to the members and `limits` values unique to that form.
const APART: [(&str, &[&str], &[&str]); 2] = [
    (
        "listing",
        &["asked", "at", "detached", "marked"],
        &["zone-loop-played"],
    ),
    (
        "preempt",
        &["pending"],
        &["mark-made", "no-detach", "no-common-clock"],
    ),
];
pub(crate) const PROVIDER_CODE: &str = "VolumeInUse";
pub(crate) const PRODUCT_REFUSAL: &str = "SingleReach";
pub(crate) const UNMARKED: &str = "KESTRIKE_CELL_BOUNDARY: unset: a successor under the gated owner is judged by its takeover boundary";
/// `left` requires the gated owner's end-record `cause` to match the full string, including `DeviceRequest`, to recognize device loss.
pub(crate) const LOST_DEVICE: &str = "Exit::Rerun(ControllerEvent): DeviceRequest";
/// The end record's cause of a former that a preempt deposed. The tenure retires with the target that its shard record names: generation 1, owner 1 and attempt 1, the one of a cycle's first start. A former that started again names a later attempt and is not recognized. `left` holds the whole string.
pub(crate) const DEPOSED: &str =
    "Exit::Retire(Target { generation: ShardGeneration(1), owner: Host(1), attempts: 1 })";
const MEMBERS: usize = 18;
const PREEMPT_MEMBERS: usize = 15;
const REFUSED_MEMBERS: usize = 12;
const ASKS: [Op; 2] = [Op::Fill, Op::Get];

/// `Last` identifies the former ledger's last line at the boundary. `at` is the ledger file's modification time when `mark` read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Last {
    pub(crate) seq: u64,
    pub(crate) key: u64,
    pub(crate) at: String,
}

/// `Silent` records why the probe got no reply: `Ended` when nobody listened at the former owner's socket, `Unanswered` when a listening owner gave no reply inside the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Silent {
    Ended,
    Unanswered,
}

impl Silent {
    #[cfg(test)]
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Ended => "ended",
            Self::Unanswered => "unanswered",
        }
    }
}

/// `former` and `successor` pair each cell's instance ID with its open's session. The successor's session is `None` until `probe` records it. `asked` and `detached` are the instants at which the detach was asked and at which its call returned, and `at` holds the instants of the two listings. `former_end` is the cause and the modification time of the former's end record, which `probe` states where nobody listened at the former's socket and an end record of the last start stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) former: (String, u64),
    pub(crate) successor: (String, Option<u64>),
    pub(crate) last_acknowledged: Option<Last>,
    pub(crate) invalidated: Vec<(u64, u64)>,
    pub(crate) excluded: Excluded,
    pub(crate) replies: Vec<(Op, Outcome)>,
    pub(crate) silent: Option<Silent>,
    pub(crate) former_end: Option<(Option<String>, String)>,
}

/// What excluded the former, with what each form of the record states beside it.
///
/// `Listing` is a detach that two listings of the provider confirm. `Preempt` is the second host's preempt of a former that stays attached: `pending` is the length and SHA-256 of the former's ledger as its pending record states them, `ledger` that of the ledger as `mark` read it, and each line of `pending` stands ahead of the preempt. The record holds nothing of the second host, whose fence record the check reads where it stands. `Refused` is a successor that the provider kept off the volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Excluded {
    Listing {
        asked: String,
        detached: String,
        at: [String; 2],
        marked: String,
        listened: bool,
        ledger: Option<(u64, String)>,
    },
    Preempt {
        listened: bool,
        pending: (u64, String),
        ledger: (u64, String),
    },
    Refused {
        asked: String,
        volume: String,
        laid: bool,
        probe: Probe,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Probe {
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) seq: Option<u64>,
}

pub(crate) fn celled(cell: &str) -> bool {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    (cell.strip_prefix("i-"))
        .is_some_and(|digits| matches!(digits.len(), 8 | 17) && digits.bytes().all(hex))
}

/// An instant has the form `YYYY-MM-DDThh:mm:ssZ` in UTC. Instants of this form order as their text orders.
pub(crate) fn instant(text: &str) -> bool {
    let shaped = text.len() == 20
        && (text.bytes().zip(*b"dddd-dd-ddTdd:dd:ddZ")).all(|(byte, form)| match form {
            b'd' => byte.is_ascii_digit(),
            mark => byte == mark,
        });
    let within = |at: usize, low: u32, high: u32| {
        let field = text.get(at..at + 2).and_then(|two| two.parse().ok());
        field.is_some_and(|field: u32| (low..=high).contains(&field))
    };
    let dated = within(5, 1, 12) && within(8, 1, 31);
    shaped && dated && within(11, 0, 23) && within(14, 0, 59) && within(17, 0, 59)
}

fn refused(what: &str) -> String {
    format!("the boundary record's {what}")
}

fn tenure(value: Option<&Value>, what: &str) -> Result<(String, Option<u64>), String> {
    let tenure = (value.and_then(Value::as_object)).filter(|tenure| tenure.len() == 2);
    let tenure = tenure.ok_or_else(|| refused(what))?;
    let cell = (tenure.get("cell").and_then(Value::as_str)).filter(|cell| celled(cell));
    let session = match tenure.get("session") {
        Some(Value::Null) => Some(None),
        Some(session) => session.as_u64().map(Some),
        None => None,
    };
    let stated = cell
        .zip(session)
        .map(|(cell, session)| (cell.to_owned(), session));
    stated.ok_or_else(|| refused(what))
}

fn timed(value: Option<&Value>, what: &str) -> Result<String, String> {
    let text = value.and_then(Value::as_str).filter(|text| instant(text));
    text.map(str::to_owned).ok_or_else(|| refused(what))
}

fn pairs(value: Option<&Value>, what: &str) -> Result<Vec<(Value, Value)>, String> {
    let pair = |entry: &Value| match entry.as_array()?.as_slice() {
        [first, second] => Some((first.clone(), second.clone())),
        _ => None,
    };
    let entries = value.and_then(Value::as_array);
    let listed = entries.and_then(|entries| entries.iter().map(pair).collect());
    listed.ok_or_else(|| refused(what))
}

fn replied(entries: Vec<(Value, Value)>) -> Option<Vec<(Op, Outcome)>> {
    const OUTCOMES: [Outcome; 6] = [
        Outcome::Acked,
        Outcome::Hit,
        Outcome::Miss,
        Outcome::Refused,
        Outcome::Error,
        Outcome::Mismatched,
    ];
    let replies = (entries.iter().zip(ASKS)).map(|((op, outcome), asked)| {
        let outcome = outcome.as_str()?;
        let outcome = OUTCOMES.into_iter().find(|known| known.word() == outcome)?;
        (op.as_str() == Some(asked.word())).then_some((asked, outcome))
    });
    let replies: Option<Vec<_>> = replies.collect();
    replies.filter(|replies| replies.len() == entries.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Listing,
    Preempt,
    Refused { laid: bool },
}

impl Kind {
    fn members(self) -> usize {
        match self {
            Self::Listing => MEMBERS,
            Self::Preempt => PREEMPT_MEMBERS,
            Self::Refused { .. } => REFUSED_MEMBERS,
        }
    }
}

/// `crossed` names the member or the word of `limits` that belongs to the other takeover form than `excluded_by` states.
fn crossed(
    object: &serde_json::Map<String, Value>,
    excluded_by: Option<&str>,
    limits: &[&str],
) -> Option<String> {
    let (own, other) = match excluded_by? {
        "listing" => (&APART[0], &APART[1]),
        "preempt" => (&APART[1], &APART[0]),
        _ => return None,
    };
    let member = other.1.iter().find(|member| object.contains_key(**member));
    let word = other.2.iter().find(|word| limits.contains(word));
    let what = match (member, word) {
        (Some(member), _) => (*member).to_owned(),
        (None, Some(word)) => format!("limits: {word}"),
        (None, None) => return None,
    };
    Some(refused(&format!(
        "{what}: it belongs to a record of the form {}, and this one states {}",
        other.0, own.0
    )))
}

fn filed(value: Option<&Value>, what: &str) -> Result<Option<(u64, String)>, String> {
    match value {
        Some(Value::Null) => Ok(None),
        Some(Value::Object(closed)) if closed.len() == 2 => {
            let bytes = closed.get("bytes").and_then(Value::as_u64);
            let digest = closed.get("sha256").and_then(Value::as_str);
            let digest = digest.filter(|digest| super::units::digest_formed(digest));
            let closed = bytes.zip(digest).ok_or_else(|| refused(what))?;
            Ok(Some((closed.0, closed.1.to_owned())))
        }
        _ => Err(refused(what)),
    }
}

fn listed(object: &serde_json::Map<String, Value>) -> Result<Excluded, String> {
    let asked = timed(object.get("asked"), "asked")?;
    let detached = timed(object.get("detached"), "detached")?;
    let at = match object
        .get("at")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([first, second]) => [timed(Some(first), "at")?, timed(Some(second), "at")?],
        _ => return Err(refused("at")),
    };
    if !(asked <= detached && detached < at[0] && at[0] < at[1]) {
        return Err(refused(
            "instants: the detach's ask is at or ahead of its return, and the return, the first listing and the second rise",
        ));
    }
    let marked = timed(object.get("marked"), "marked")?;
    let listened = object.get("listened").and_then(Value::as_bool);
    let listened = listened.ok_or_else(|| refused("listened"))?;
    let ledger = filed(object.get("ledger"), "ledger")?;
    Ok(Excluded::Listing {
        asked,
        detached,
        at,
        marked,
        listened,
        ledger,
    })
}

fn preempted(object: &serde_json::Map<String, Value>) -> Result<Excluded, String> {
    let listened = object.get("listened").and_then(Value::as_bool);
    let listened = listened.ok_or_else(|| refused("listened"))?;
    let stated = |member: &str| filed(object.get(member), member)?.ok_or_else(|| refused(member));
    Ok(Excluded::Preempt {
        listened,
        pending: stated("pending")?,
        ledger: stated("ledger")?,
    })
}

fn kept_out(object: &serde_json::Map<String, Value>, laid: bool) -> Result<Excluded, String> {
    let stated = || {
        refused(
            "refusals: the provider's code VolumeInUse with its instant and its volume, and the product's variant SingleReach",
        )
    };
    let refusals = (object.get("refusals").and_then(Value::as_object))
        .filter(|refusals| refusals.len() == 2)
        .ok_or_else(stated)?;
    let provider = (refusals.get("provider").and_then(Value::as_object))
        .filter(|provider| provider.len() == 3)
        .ok_or_else(stated)?;
    let word = |value: Option<&Value>, fixed: &str| value.and_then(Value::as_str) == Some(fixed);
    if !word(provider.get("code"), PROVIDER_CODE) || !word(refusals.get("product"), PRODUCT_REFUSAL)
    {
        return Err(stated());
    }
    let asked = timed(provider.get("at"), "refusals")?;
    let volume = (provider.get("volume").and_then(Value::as_str))
        .filter(|volume| crate::failover::records::VolumeId::new(volume).is_some())
        .ok_or_else(stated)?;
    let probe = (object.get("probe").and_then(Value::as_object)).filter(|probe| probe.len() == 3);
    let number = |key: &str| probe.and_then(|probe| probe.get(key)?.as_u64());
    let seq = match probe.and_then(|probe| probe.get("seq")) {
        Some(Value::Null) => Some(None),
        Some(seq) => seq.as_u64().map(Some),
        None => None,
    };
    let probe = (number("key").zip(number("version")).zip(seq))
        .map(|((key, version), seq)| Probe { key, version, seq })
        .ok_or_else(|| refused("probe"))?;
    Ok(Excluded::Refused {
        asked,
        volume: volume.to_owned(),
        laid,
        probe,
    })
}

impl Record {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let value: Value = (text.strip_suffix('\n'))
            .and_then(|line| serde_json::from_str(line).ok())
            .filter(|value: &Value| format!("{value}\n") == text)
            .ok_or("the boundary record is no canonical line")?;
        let object = value.as_object().ok_or_else(|| refused("members"))?;
        let silent = match object.get("silent").map(Value::as_str) {
            None => None,
            Some(Some("ended")) => Some(Silent::Ended),
            Some(Some("unanswered")) => Some(Silent::Unanswered),
            Some(_) => return Err(refused("silent")),
        };
        let word = |key: &str| object.get(key).and_then(Value::as_str);
        let limits: Option<Vec<&str>> = (object.get("limits").and_then(Value::as_array))
            .and_then(|limits| limits.iter().map(Value::as_str).collect());
        let limits = limits.unwrap_or_default();
        if let Some(why) = crossed(object, word("excluded_by"), &limits) {
            return Err(why);
        }
        let kind = match (word("excluded_by"), word("store")) {
            (Some("listing"), Some("carried")) if limits == LIMITS => Some(Kind::Listing),
            (Some("preempt"), Some("carried")) if limits == PREEMPT_LIMITS => Some(Kind::Preempt),
            (Some("refused"), Some("one-host")) if limits == REFUSED_LIMITS => {
                Some(Kind::Refused { laid: true })
            }
            (Some("refused"), Some("one-host")) if limits == REFUSED_LIMITS[..2] => {
                Some(Kind::Refused { laid: false })
            }
            _ => None,
        };
        let Some(kind) = kind else {
            return Err(refused("excluded_by, store or limits"));
        };
        if object.len() != kind.members() + usize::from(silent.is_some()) {
            return Err(refused("members"));
        }
        let run = word("run").filter(|run| super::ledger::named(run));
        let cycle = object.get("cycle").and_then(Value::as_u64);
        let (run, cycle) = run.zip(cycle).ok_or_else(|| refused("run or cycle"))?;
        let (former, successor) = (
            tenure(object.get("former"), "former")?,
            tenure(object.get("successor"), "successor")?,
        );
        let former = (former.1.map(|session| (former.0, session)))
            .filter(|former| former.0 != successor.0)
            .ok_or_else(|| refused("former"))?;
        let excluded = match kind {
            Kind::Listing => listed(object)?,
            Kind::Preempt => preempted(object)?,
            Kind::Refused { laid } => kept_out(object, laid)?,
        };
        let taken = !matches!(kind, Kind::Refused { .. });
        if !taken && successor.1.is_some() {
            return Err(refused(
                "successor: a refused successor opened under no session",
            ));
        }
        let last_seq = match object.get("last_seq") {
            Some(Value::Null) => None,
            Some(seq) => Some(seq.as_u64().ok_or_else(|| refused("last_seq"))?),
            None => return Err(refused("last_seq")),
        };
        let last_acknowledged = match object.get("last_acknowledged") {
            Some(Value::Null) => None,
            Some(Value::Object(last)) if last.len() == 3 => {
                let numbers = (last.get("seq").and_then(Value::as_u64))
                    .zip(last.get("key").and_then(Value::as_u64));
                let (seq, key) = numbers.ok_or_else(|| refused("last_acknowledged"))?;
                let at = timed(last.get("at"), "last_acknowledged")?;
                Some(Last { seq, key, at })
            }
            _ => return Err(refused("last_acknowledged")),
        };
        if last_seq != last_acknowledged.as_ref().map(|last| last.seq) {
            return Err(refused("last_seq: it is the seq of last_acknowledged"));
        }
        let invalidated = match taken {
            true => pairs(object.get("invalidated"), "invalidated")?,
            false => Vec::new(),
        };
        let invalidated: Option<Vec<(u64, u64)>> = (invalidated.iter())
            .map(|(key, version)| key.as_u64().zip(version.as_u64()))
            .collect();
        let invalidated = invalidated
            .filter(|invalidated| last_seq.is_some() || invalidated.is_empty())
            .ok_or_else(|| refused("invalidated"))?;
        let replies = pairs(object.get("replies"), "replies")?;
        let replies = replied(replies).ok_or_else(|| {
            refused("replies: a reply of the fill, then a reply of the get, and no other")
        })?;
        let whole = replies.len() == ASKS.len();
        if let Excluded::Refused { probe, .. } = &excluded {
            let acked = replies.first() == Some(&(Op::Fill, Outcome::Acked));
            let next = last_seq.and_then(|last| last.checked_add(1));
            let placed = match probe.seq {
                Some(seq) => acked && Some(seq) == next,
                None => !acked && next.is_some(),
            };
            if !placed {
                return Err(refused(
                    "probe: its seq is the line behind last_seq where the fill was acknowledged, and null elsewhere",
                ));
            }
        }
        let unasked = replies.is_empty() && silent.is_none();
        let probed = successor.1.is_some();
        if let Excluded::Listing { ledger, .. } = &excluded
            && ledger.is_some() != probed
        {
            return Err(refused(
                "ledger: the probe states it with the successor's session",
            ));
        }
        let worded = match (taken, probed) {
            (true, false) => unasked,
            (true, true) => whole != silent.is_some(),
            (false, _) => unasked || whole != silent.is_some(),
        };
        if !worded {
            return Err(refused(
                "silent: it stands where a probed record holds fewer than two replies, and nowhere else",
            ));
        }
        let former_end = match (taken, object.get("former_end")) {
            (false, None) | (true, Some(Value::Null)) => None,
            (true, Some(Value::Object(end))) if end.len() == 2 => {
                let cause = match end.get("cause") {
                    Some(Value::Null) => Some(None),
                    Some(cause) => (cause.as_str())
                        .filter(|cause| !cause.is_empty() && cause.len() <= CAUSE_LIMIT)
                        .map(|cause| Some(cause.to_owned())),
                    None => None,
                };
                let cause = cause.ok_or_else(|| refused("former_end"))?;
                Some((cause, timed(end.get("at"), "former_end")?))
            }
            _ => return Err(refused("former_end")),
        };
        if former_end.is_some() && !(silent == Some(Silent::Ended) && replies.is_empty()) {
            return Err(refused(
                "former_end: it stands beside silent as ended and no reply, and nowhere else",
            ));
        }
        Ok(Self {
            run: run.to_owned(),
            cycle,
            former,
            successor,
            last_acknowledged,
            invalidated,
            excluded,
            replies,
            silent,
            former_end,
        })
    }

    #[cfg(test)]
    pub(crate) fn line(&self) -> String {
        let tenure = |cell: &str, session: Option<u64>| serde_json::json!({"cell": cell, "session": session});
        let replies: Vec<[&str; 2]> = (self.replies.iter())
            .map(|(op, outcome)| [op.word(), outcome.word()])
            .collect();
        let last = self.last_acknowledged.as_ref();
        let mut value = serde_json::json!({
            "run": self.run,
            "cycle": self.cycle,
            "former": tenure(&self.former.0, Some(self.former.1)),
            "successor": tenure(&self.successor.0, self.successor.1),
            "last_seq": last.map(|last| last.seq),
            "last_acknowledged": last.map(|last| serde_json::json!({"seq": last.seq, "key": last.key, "at": last.at})),
            "replies": replies,
        });
        match &self.excluded {
            Excluded::Listing {
                asked,
                detached,
                at,
                marked,
                listened,
                ledger,
            } => {
                let closed = ledger.as_ref();
                value["invalidated"] = serde_json::json!(self.invalidated);
                value["asked"] = asked.as_str().into();
                value["detached"] = detached.as_str().into();
                value["at"] = serde_json::json!(at);
                value["marked"] = marked.as_str().into();
                value["listened"] = (*listened).into();
                value["ledger"] =
                    serde_json::json!(closed.map(
                        |(bytes, digest)| serde_json::json!({"bytes": bytes, "sha256": digest})
                    ));
                value["former_end"] = serde_json::json!(
                    (self.former_end.as_ref())
                        .map(|(cause, at)| serde_json::json!({"cause": cause, "at": at}))
                );
                value["excluded_by"] = "listing".into();
                value["store"] = "carried".into();
                value["limits"] = serde_json::json!(LIMITS);
            }
            Excluded::Preempt {
                listened,
                pending,
                ledger,
            } => {
                let filed = |(bytes, digest): &(u64, String)| serde_json::json!({"bytes": bytes, "sha256": digest});
                value["invalidated"] = serde_json::json!(self.invalidated);
                value["listened"] = (*listened).into();
                value["pending"] = filed(pending);
                value["ledger"] = filed(ledger);
                value["former_end"] = serde_json::json!(
                    (self.former_end.as_ref())
                        .map(|(cause, at)| serde_json::json!({"cause": cause, "at": at}))
                );
                value["excluded_by"] = "preempt".into();
                value["store"] = "carried".into();
                value["limits"] = serde_json::json!(PREEMPT_LIMITS);
            }
            Excluded::Refused {
                asked,
                volume,
                laid,
                probe,
            } => {
                value["refusals"] = serde_json::json!({
                    "provider": {"code": PROVIDER_CODE, "at": asked, "volume": volume},
                    "product": PRODUCT_REFUSAL,
                });
                value["probe"] = serde_json::json!({"key": probe.key, "version": probe.version, "seq": probe.seq});
                value["excluded_by"] = "refused".into();
                value["store"] = "one-host".into();
                value["limits"] = serde_json::json!(REFUSED_LIMITS[..2 + usize::from(*laid)]);
            }
        }
        if let Some(silent) = self.silent {
            value["silent"] = silent.word().into();
        }
        format!("{value}\n")
    }

    #[cfg(test)]
    pub(crate) fn asked_mut(&mut self) -> &mut String {
        match &mut self.excluded {
            Excluded::Listing { asked, .. } => asked,
            _ => panic!("the record states no detach"),
        }
    }

    #[cfg(test)]
    pub(crate) fn listened_mut(&mut self) -> &mut bool {
        match &mut self.excluded {
            Excluded::Listing { listened, .. } | Excluded::Preempt { listened, .. } => listened,
            Excluded::Refused { .. } => panic!("a refused record states no look at mark"),
        }
    }

    #[cfg(test)]
    pub(crate) fn ledger_mut(&mut self) -> &mut Option<(u64, String)> {
        match &mut self.excluded {
            Excluded::Listing { ledger, .. } => ledger,
            _ => panic!("the record's probe closes no ledger"),
        }
    }

    /// Whether the record is one of a successor that took the volume over, behind a detach or by a preempt.
    pub(crate) fn taken_over(&self) -> bool {
        !matches!(self.excluded, Excluded::Refused { .. })
    }

    /// `alone` builds the refused successor's boundary on the former owner's `cell`, using `state` as the state directory.
    ///
    /// # Errors
    ///
    /// `alone` returns `Err` if `cell` is not the record's former cell, if the record differs from the highest `cell-boundary.<ordinal>` of `state` at or below `last`, if it holds no reply and no `silent`, or if `attached_volume` does not return `volume` for `state`.
    fn alone(
        &self,
        cell: &str,
        (state, last): (&std::path::Path, u64),
        (volume, probe): (&str, &Probe),
    ) -> Result<Boundary<'_>, String> {
        if cell != self.former.0 {
            return Err(
                "the boundary record of a refused successor names another former cell than this host"
                    .to_owned(),
            );
        }
        let stands = ordinals(state, "boundary")
            .map_err(|error| format!("the boundary records: {:?}", error.kind()))?;
        let highest = stands.into_iter().filter(|ordinal| *ordinal <= last).max();
        let name = super::exercise::record_name("boundary", highest.unwrap_or(last));
        let own =
            state::read(state, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
        if own.and_then(|text| Self::parse(&text).ok()).as_ref() != Some(self) {
            return Err(format!(
                "the boundary record is another than {name} of this state directory"
            ));
        }
        if self.replies.is_empty() && self.silent.is_none() {
            return Err(
                "the boundary record holds no reply of the owner: the case refused did not end"
                    .to_owned(),
            );
        }
        if super::binding::attached_volume(state)?.as_deref() != Some(volume) {
            return Err(
                "the boundary record's volume is not the mappings record's volume of attached reach"
                    .to_owned(),
            );
        }
        let last_seq = self.last_acknowledged.as_ref().map(|last| last.seq);
        let probed = probe.seq.map(|seq| (seq, probe.key, probe.version));
        let silent = self.silent.is_some();
        Ok(Boundary::refused(
            self.former.1,
            last_seq,
            probed,
            &self.replies,
            silent,
        ))
    }

    /// `timely` is the last line that counts as one ahead of the boundary. In a listing's record the last acknowledgment's instant is held to the second listing's. A preempt's record needs no instant: `last_seq` is the last line of `pending`.
    fn timely(&self) -> Option<u64> {
        let last = self.last_acknowledged.as_ref()?;
        let late = match &self.excluded {
            Excluded::Listing { at, .. } => last.at > at[1],
            Excluded::Preempt { .. } | Excluded::Refused { .. } => false,
        };
        match late {
            true => last.seq.checked_sub(1),
            false => Some(last.seq),
        }
    }

    /// `left` is the former's own end, its cause and its instant, where nobody listened at `mark` and at `probe` and the end record's cause is the one of the record's form. Behind a detach that is [`LOST_DEVICE`], with an instant at or behind the last acknowledgment's and the ask's and ahead of the second listing's; a record with no acknowledged line shows no such end. Behind a preempt it is [`DEPOSED`], and no instant is compared: the two hosts share no clock.
    fn left(&self) -> Option<(&str, &str)> {
        let (cause, at) = self.former_end.as_ref()?;
        let ended = self.silent == Some(Silent::Ended);
        match &self.excluded {
            Excluded::Listing {
                asked,
                at: listings,
                listened,
                ..
            } => {
                let acknowledged = &self.last_acknowledged.as_ref()?.at;
                let lost = cause.as_deref() == Some(LOST_DEVICE);
                let between = acknowledged <= at && asked <= at && at < &listings[1];
                (ended && !listened && lost && between).then_some((LOST_DEVICE, at.as_str()))
            }
            Excluded::Preempt { listened, .. } => {
                let deposed = cause.as_deref() == Some(DEPOSED);
                (ended && !listened && deposed).then_some((DEPOSED, at.as_str()))
            }
            Excluded::Refused { .. } => None,
        }
    }

    fn takeover(&self, store: Store) -> Result<Takeover<'_>, String> {
        let session = (self.successor.1)
            .ok_or("the boundary record names no successor session: the probe has not run")?;
        Ok(Takeover {
            former: Tenure {
                cell: Cell(&self.former.0),
                session: self.former.1,
            },
            successor: Tenure {
                cell: Cell(&self.successor.0),
                session,
            },
            last_seq: self.timely(),
            marked: self.last_acknowledged.as_ref().map(|last| last.seq),
            replies: &self.replies,
            store,
            silent: self.silent.is_some(),
            ended: self.left(),
        })
    }

    fn stated(&self, former: &Ledger) -> Result<(), String> {
        let Some(last) = &self.last_acknowledged else {
            return Ok(());
        };
        let marked = usize::try_from(last.seq).ok();
        let Some(line) = marked.and_then(|at| former.lines.get(at)) else {
            return Err(refused(
                "last_acknowledged: the peer's ledger holds no line at that seq",
            ));
        };
        if line.key != last.key {
            return Err(refused(
                "last_acknowledged: the peer's ledger holds another key at that seq",
            ));
        }
        let ahead = former.lines.iter().filter(|line| line.seq <= last.seq);
        let invalidated: Vec<(u64, u64)> = ahead
            .filter(|line| line.op == Op::Invalidate)
            .map(|line| (line.key, line.version))
            .collect();
        if invalidated != self.invalidated {
            return Err(refused(
                "invalidated: the peer's ledger holds other invalidations at or below last_seq",
            ));
        }
        Ok(())
    }
}

pub(crate) fn given(
    composition: Composition,
    event: Event,
    (peer, boundary): (bool, bool),
) -> Result<(), String> {
    let Composition::Cache { .. } = composition else {
        return Ok(());
    };
    match (event == Event::Successor, peer, boundary) {
        (false, false, false) | (true, true, true) => Ok(()),
        (true, true, false) => Err(UNMARKED.to_owned()),
        _ => Err(GATED_SUCCESSOR.to_owned()),
    }
}

pub(crate) fn read(exercise: &Exercise) -> Result<Option<Record>, String> {
    let Some(path) = &exercise.boundary else {
        return Ok(None);
    };
    let name = Reader::name(BOUNDARY);
    let unread = || format!("{name} is unreadable");
    let file = path.file_name().and_then(|file| file.to_str());
    let limit = state::TEXT_LIMIT;
    let read = (path.parent().zip(file)).map(|(dir, file)| state::read_bounded(dir, file, limit));
    let text = match read {
        Some(Ok(Some(bytes))) if bytes.len() <= limit => String::from_utf8(bytes).ok(),
        _ => None,
    };
    let record =
        Record::parse(&text.ok_or_else(unread)?).map_err(|why| format!("{name}: {why}"))?;
    let base = &exercise.base;
    if (record.run.as_str(), record.cycle) != (base.run.as_str(), base.cycle) {
        return Err(format!(
            "{name}: the boundary record names another run or cycle than this cell's"
        ));
    }
    match (record.taken_over(), exercise.peer.is_some()) {
        (true, true) | (false, false) => Ok(Some(record)),
        (true, false) => Err(format!(
            "{name}: a takeover's record is judged beside the peer's open record and ledger"
        )),
        (false, true) => Err(format!(
            "{name}: a refused successor left no open record and no ledger, so its record takes no peer"
        )),
    }
}

fn reopened(base: &Base, last: u64, taken: u64) -> Result<bool, String> {
    let dir = base.state.as_path();
    let unread = |error: std::io::Error| format!("the open records: {:?}", error.kind());
    for ordinal in ordinals(dir, "open").map_err(unread)? {
        let earlier = match ordinal < last {
            true => opening(dir, ordinal, base)?,
            false => None,
        };
        let took = |(open, _): (Opening, String)| {
            open.open != Opened::Refused && open.session == Some(taken)
        };
        if earlier.is_some_and(took) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
pub(crate) fn closed(path: &std::path::Path) -> std::io::Result<(u64, String)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let bytes = file.metadata()?.len();
    Ok((bytes, super::tools::sha256_through(&file)?))
}

/// `begun` returns the zero-based index of the last line in the `pending.0`-byte prefix (`None` for the header alone), together with the byte length and SHA-256 of the entire rendered ledger.
///
/// # Errors
///
/// `begun` returns `Err` unless a row ends at byte `pending.0` and the rows up to it hash to `pending.1`.
pub(crate) fn begun(
    ledger: &Ledger,
    pending: &(u64, String),
) -> Result<(Option<u64>, (u64, String)), String> {
    use sha2::Digest;
    let rendered = |row: serde_json::Result<String>| row.map_err(|error| error.to_string());
    let header = std::iter::once(rendered(serde_json::to_string(&ledger.header)));
    let lines = (ledger.lines.iter()).map(|line| rendered(serde_json::to_string(line)));
    let (mut whole, mut bytes, mut ahead) = (sha2::Sha256::new(), 0_u64, None);
    for (row, text) in header.chain(lines).enumerate() {
        let text = text? + "\n";
        whole.update(text.as_bytes());
        bytes += text.len() as u64;
        if bytes == pending.0 {
            ahead = Some((row as u64, super::tools::hex(&whole.clone().finalize())));
        }
    }
    let Some((row, digest)) = ahead else {
        return Err(format!(
            "the ledger holds no row that ends at byte {}, the length that the pending record states",
            pending.0
        ));
    };
    if digest != pending.1 {
        return Err(format!(
            "the ledger's first {} bytes have another SHA-256 than the pending record states",
            pending.0
        ));
    }
    let whole = super::tools::hex(&whole.finalize());
    Ok((row.checked_sub(1), (bytes, whole)))
}

/// `boundary` is the boundary that the rules take from `record`, on the host whose start `last` is judged with the open record `open`. `peer` is the former's ledger as it was carried, with the length and SHA-256 of its file.
///
/// # Errors
///
/// `boundary` returns `Err` where the record's form is another than the start's, which takes a preempt's record behind a made mark and a listing's behind none; where the peer's ledger is another file than the record's `ledger`, or holds another line or other bytes at the end of `pending` than the record states; where the successor session is of no open of this cell; and as [`Record::stated`] and [`Takeover::boundary`] do.
pub(crate) fn boundary<'r>(
    record: &'r Record,
    base: &Base,
    (last, open): (u64, &Opening),
    peer: Option<(&Ledger, &(u64, String))>,
) -> Result<Boundary<'r>, String> {
    let name = Reader::name(BOUNDARY);
    let named = |why: String| format!("{name}: {why}");
    let cell = instance().ok_or_else(|| named("this host's instance ID is unread".to_owned()))?;
    let (ledger, pending, reader) = match &record.excluded {
        Excluded::Listing { ledger, .. } => (ledger.as_ref(), None, "probe closed"),
        Excluded::Preempt {
            ledger, pending, ..
        } => (Some(ledger), Some(pending), "mark read"),
        Excluded::Refused { volume, probe, .. } => {
            let judged = (base.state.as_path(), last);
            return record.alone(&cell, judged, (volume, probe)).map_err(named);
        }
    };
    let made = super::super::gated::takeover::made_at(base, last).map_err(named)?;
    match (made, pending.is_some()) {
        (true, true) | (false, false) => {}
        (true, false) => {
            return Err(named(format!(
                "start {last} took over on a made mark, and the boundary record states a listing behind a detach"
            )));
        }
        (false, true) => {
            return Err(named(format!(
                "the boundary record states a preempt, and start {last} was given no form that takes a made mark"
            )));
        }
    }
    let succeeding = cell == record.successor.0;
    let taken = (record.successor.1)
        .filter(|taken| succeeding && open.open != Opened::Refused && open.session != Some(*taken));
    let store = match taken {
        None => Store::Carried,
        Some(taken) if reopened(base, last, taken)? => Store::Reopened,
        Some(_) => {
            return Err(named(
                "the boundary record names a successor session that no open of this cell in this cycle holds"
                    .to_owned(),
            ));
        }
    };
    if let Some((former, read)) = peer.filter(|_| succeeding) {
        if Some(read) != ledger {
            return Err(named(format!(
                "the peer's ledger is another file than the one the former's {reader}, by its length or its SHA-256"
            )));
        }
        if let Some(pending) = pending {
            let (last, rendered) = begun(former, pending).map_err(named)?;
            if rendered != *read {
                return Err(named(
                    "the peer's ledger holds other bytes than the rows its writer renders, so its beginning is unread"
                        .to_owned(),
                ));
            }
            if last != record.last_acknowledged.as_ref().map(|last| last.seq) {
                return Err(named(refused(
                    "last_seq: it is the last line of the ledger's beginning that pending states",
                )));
            }
        }
        record.stated(former).map_err(named)?;
    }
    let takeover = record.takeover(store).map_err(named)?;
    takeover.boundary(Cell(&cell)).map_err(named)
}

pub(crate) fn answered(
    out: &mut impl std::io::Write,
    invalidated: &[(u64, u64, Stood)],
) -> std::io::Result<()> {
    invalidated.iter().try_for_each(|(key, version, stood)| {
        let line = serde_json::json!({"key": key, "version": version, "answer": stood.word()});
        super::measure::tagged(out, INVALIDATED, &line.to_string())
    })
}

#[cfg(test)]
thread_local! {
    pub(crate) static INSTANCE: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn instance() -> Option<String> {
    #[cfg(test)]
    if let Some(stood) = INSTANCE.with_borrow(Clone::clone) {
        return Some(stood);
    }
    let host = super::binding::Host::system();
    host.instance_and_boot().map(|(instance, _)| instance)
}
