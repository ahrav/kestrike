//! `check` reads the takeover boundary from `cell-boundary.<ordinal>` and passes it to the rules.

pub(crate) mod preempt;
#[cfg(test)]
mod preempt_tests;

use serde_json::Value;

use self::preempt::{Preempt, Reading};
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
pub(crate) const PROVIDER_CODE: &str = "VolumeInUse";
pub(crate) const PRODUCT_REFUSAL: &str = "SingleReach";
pub(crate) const UNMARKED: &str = "KESTRIKE_CELL_BOUNDARY: unset: a successor under the gated owner is judged by its takeover boundary";
/// `left` requires the gated owner's end-record `cause` to match the full string, including `DeviceRequest`, to recognize device loss.
pub(crate) const LOST_DEVICE: &str = "Exit::Rerun(ControllerEvent): DeviceRequest";
/// The cause of a gated owner whose cache met the device's refusal of a command ahead of a Report that showed another holder: the status withdraws the authority with no flip request, and the last row of `withdrawn` of `host/serve.rs` names the exit. A store client that withdrew gives it too.
pub(crate) const WITHDRAWN: &str = "Exit::Rerun(Withdrawn)";
const MEMBERS: usize = 18;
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

/// `former` and `successor` pair each cell's instance ID with its open's session. The successor's session is `None` until `probe` records it. `asked` and `detached` are the instants at which the detach was asked and at which its call returned, and `at` holds the instants of the two listings. `former_end` is the cause and the modification time of the former's end record. In the record of a listing `probe` states it where nobody listened at the former's socket and an end record of the last start stands. In a preempt's `mark` states it once it is known, and else `probe`, whoever answered. `former_end_refused` is why a preempt's `probe` states no end behind the replies that it got: its reading of the entry at the end record's name was refused or failed, as for an end of another launch. The check that knows the preempt gives no pass over a record that holds it.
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
    pub(crate) former_end_refused: Option<String>,
}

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
    Preempt(Preempt),
    Refused {
        asked: String,
        volume: String,
        laid: bool,
        probe: Probe,
    },
}

impl Excluded {
    /// The reading of the former's ledger that `probe` closes, `None` within until it has. A refused successor's record holds no such member.
    pub(crate) fn closed(&self) -> Option<&Option<Reading>> {
        match self {
            Self::Listing { ledger, .. } | Self::Preempt(Preempt { ledger, .. }) => Some(ledger),
            Self::Refused { .. } => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn closed_mut(&mut self) -> Option<&mut Option<Reading>> {
        match self {
            Self::Listing { ledger, .. } | Self::Preempt(Preempt { ledger, .. }) => Some(ledger),
            Self::Refused { .. } => None,
        }
    }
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
    let ledger = match object.get("ledger") {
        Some(Value::Null) => None,
        Some(Value::Object(closed)) if closed.len() == 2 => {
            let bytes = closed.get("bytes").and_then(Value::as_u64);
            let digest = closed.get("sha256").and_then(Value::as_str);
            let digest = digest.filter(|digest| super::units::digest_formed(digest));
            let closed = bytes.zip(digest).ok_or_else(|| refused("ledger"))?;
            Some((closed.0, closed.1.to_owned()))
        }
        _ => return Err(refused("ledger")),
    };
    Ok(Excluded::Listing {
        asked,
        detached,
        at,
        marked,
        listened,
        ledger,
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
        if let Some(why) = preempt::mixed(object) {
            return Err(why);
        }
        let form = match (word("excluded_by"), word("store")) {
            (Some("listing"), Some("carried")) if limits == LIMITS => Some((MEMBERS, false)),
            (Some(preempt::EXCLUDED_BY), Some("carried")) if limits == preempt::LIMITS => {
                Some((preempt::MEMBERS, false))
            }
            (Some("refused"), Some("one-host")) if limits == REFUSED_LIMITS => {
                Some((REFUSED_MEMBERS, true))
            }
            (Some("refused"), Some("one-host")) if limits == REFUSED_LIMITS[..2] => {
                Some((REFUSED_MEMBERS, false))
            }
            _ => None,
        };
        let Some((members, laid)) = form else {
            return Err(refused("excluded_by, store or limits"));
        };
        // An older record holds no such member and reads as it did.
        let former_end_refused = match object.get("former_end_refused") {
            None => None,
            Some(why) => {
                let why = why.as_str();
                let why = why.filter(|why| !why.is_empty() && why.len() <= CAUSE_LIMIT);
                Some(why.ok_or_else(|| refused("former_end_refused"))?.to_owned())
            }
        };
        let optional = usize::from(silent.is_some()) + usize::from(former_end_refused.is_some());
        if object.len() != members + optional {
            return Err(refused("members"));
        }
        let run = word("run").filter(|run| super::ledger::named(run));
        let cycle = object.get("cycle").and_then(Value::as_u64);
        let (run, cycle) = run.zip(cycle).ok_or_else(|| refused("run or cycle"))?;
        let preempted = match members {
            preempt::MEMBERS => Some(preempt::parsed(object)?),
            _ => None,
        };
        let former = preempted.as_ref().map(|(former, _)| former);
        let (former, successor) = (
            tenure(former.or(object.get("former")), "former")?,
            tenure(object.get("successor"), "successor")?,
        );
        let former = (former.1.map(|session| (former.0, session)))
            .filter(|former| former.0 != successor.0)
            .ok_or_else(|| refused("former"))?;
        let excluded = match (preempted, members) {
            (Some((_, preempt)), _) => Excluded::Preempt(preempt),
            (None, MEMBERS) => listed(object)?,
            (None, _) => kept_out(object, laid)?,
        };
        let taken = excluded.closed().is_some();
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
        if let Some(ledger) = excluded.closed()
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
        let listed = matches!(excluded, Excluded::Listing { .. });
        let unheard = silent == Some(Silent::Ended) && replies.is_empty();
        if listed && former_end.is_some() && !unheard {
            return Err(refused(
                "former_end: it stands beside silent as ended and no reply, and nowhere else",
            ));
        }
        let preempted = matches!(excluded, Excluded::Preempt(_));
        if former_end_refused.is_some() && !(preempted && probed && former_end.is_none()) {
            return Err(refused(
                "former_end_refused: it stands in a probed record of a preempt that states no former_end, and nowhere else",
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
            former_end_refused,
        })
    }

    #[cfg(test)]
    pub(crate) fn line(&self) -> String {
        let tenure = |cell: &str, session: Option<u64>| serde_json::json!({"cell": cell, "session": session});
        let replies: Vec<[&str; 2]> = (self.replies.iter())
            .map(|(op, outcome)| [op.word(), outcome.word()])
            .collect();
        let last = self.last_acknowledged.as_ref();
        let former_end = (self.former_end.as_ref())
            .map(|(cause, at)| serde_json::json!({"cause": cause, "at": at}));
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
                value["former_end"] = former_end.into();
                value["excluded_by"] = "listing".into();
                value["store"] = "carried".into();
                value["limits"] = serde_json::json!(LIMITS);
            }
            Excluded::Preempt(preempt) => {
                value["invalidated"] = serde_json::json!(self.invalidated);
                value["former_end"] = former_end.into();
                preempt.stated(&mut value);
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
        if let Some(why) = &self.former_end_refused {
            value["former_end_refused"] = why.as_str().into();
        }
        format!("{value}\n")
    }

    #[cfg(test)]
    pub(crate) fn asked_mut(&mut self) -> &mut String {
        match &mut self.excluded {
            Excluded::Listing { asked, .. } => asked,
            Excluded::Preempt(_) => panic!("a preempt's record states no detach"),
            Excluded::Refused { .. } => panic!("a refused record states no detach"),
        }
    }

    #[cfg(test)]
    pub(crate) fn listened_mut(&mut self) -> &mut bool {
        match &mut self.excluded {
            Excluded::Listing { listened, .. } => listened,
            Excluded::Preempt(preempt) => &mut preempt.listened,
            Excluded::Refused { .. } => panic!("a refused record states no look at mark"),
        }
    }

    #[cfg(test)]
    pub(crate) fn ledger_mut(&mut self) -> &mut Option<(u64, String)> {
        let closed = self.excluded.closed_mut();
        closed.expect("a refused record closes no ledger")
    }

    /// `taken_over` is true for the record of a successor that opened a copy of the former owner's store: a listing's and a preempt's.
    pub(crate) fn taken_over(&self) -> bool {
        self.excluded.closed().is_some()
    }

    /// `armed` holds the record's form to the start that is judged, `last` of `dir`. A preempt's record judges a start that a takeover's form armed, whose record `cell-takeover.<ordinal>` states the same word, and every other record a start that left no such record. So no check without the preempt's own evidence takes that record, and the check of an armed cycle takes no record that names a detach.
    ///
    /// # Errors
    ///
    /// `armed` returns `Err` for the two other pairings, for two words that differ and for a read that fails.
    fn armed(&self, dir: &std::path::Path, last: u64) -> Result<(), String> {
        let name = super::exercise::record_name("takeover", last);
        let text =
            state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
        let stated = |text: &str| -> Option<String> {
            let value: Value = serde_json::from_str(text).ok()?;
            Some(value.get("takeover")?.as_str()?.to_owned())
        };
        match (&self.excluded, text) {
            (Excluded::Preempt(Preempt { form, .. }), Some(text)) => match stated(&text) {
                Some(word) if word == *form => Ok(()),
                word => Err(format!(
                    "form: the former's start was given {form}, and {name} states {}",
                    word.as_deref().unwrap_or("no word")
                )),
            },
            (Excluded::Preempt(_), None) => Err(format!(
                "the boundary record names a preempt on a made mark, and no {name} stands"
            )),
            (_, None) => Ok(()),
            (_, Some(_)) => Err(format!(
                "{name} stands: a boundary record that names no preempt judges no start of a takeover's form"
            )),
        }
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

    fn timely(&self) -> Option<u64> {
        let last = self.last_acknowledged.as_ref()?;
        let late = match &self.excluded {
            Excluded::Listing { at, .. } => last.at > at[1],
            Excluded::Preempt(_) | Excluded::Refused { .. } => false,
        };
        match late {
            true => last.seq.checked_sub(1),
            false => Some(last.seq),
        }
    }

    /// `left` is the former's own end, its cause and its instant, where the record shows a former that the product ended on the loss of its device between the detach's ask and the boundary: nobody listened at `mark` and at `probe`, the end record's cause is [`LOST_DEVICE`], and its instant lies at or behind the last acknowledgment's and the ask's and ahead of the second listing's. A record with no acknowledged line shows no such end. A preempt's record shows the former's own end where nobody listened at `mark`, nobody answered `probe`, and the cause is one that [`preempt::deposed`] takes. Its instants are compared with none.
    fn left(&self) -> Option<(&str, &str)> {
        if let Excluded::Preempt(Preempt {
            listened, beside, ..
        }) = &self.excluded
        {
            let (cause, at) = self.former_end.as_ref()?;
            let unheard = self.silent == Some(Silent::Ended) && self.replies.is_empty();
            let session = beside.session.unwrap_or(self.former.1);
            let deposed = |cause: &&str| preempt::deposed(cause, session);
            let cause = cause.as_deref().filter(deposed)?;
            return (unheard && !listened).then_some((cause, at.as_str()));
        }
        let Excluded::Listing {
            asked,
            at: listings,
            listened,
            ..
        } = &self.excluded
        else {
            return None;
        };
        let (cause, at) = self.former_end.as_ref()?;
        let acknowledged = &self.last_acknowledged.as_ref()?.at;
        let unheard = self.silent == Some(Silent::Ended) && !listened;
        let lost = cause.as_deref() == Some(LOST_DEVICE);
        let between = acknowledged <= at && asked <= at && at < &listings[1];
        (unheard && lost && between).then_some((LOST_DEVICE, at.as_str()))
    }

    fn takeover(&self, store: Store, former: u64) -> Result<Takeover<'_>, String> {
        let session = (self.successor.1)
            .ok_or("the boundary record names no successor session: the probe has not run")?;
        Ok(Takeover {
            former: Tenure {
                cell: Cell(&self.former.0),
                session: former,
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

    pub(crate) fn stated(&self, former: &Ledger) -> Result<(), String> {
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

/// `text_at` is the text of the record file at `path`, or `None` for one that does not read, that passes a record file's size or that is no text.
pub(crate) fn text_at(path: &std::path::Path) -> Option<String> {
    let (dir, file) = path.parent().zip(path.file_name()?.to_str())?;
    state::read(dir, file).ok()?
}

pub(crate) fn read(exercise: &Exercise) -> Result<Option<Record>, String> {
    let Some(path) = &exercise.boundary else {
        return Ok(None);
    };
    let name = Reader::name(BOUNDARY);
    let text = text_at(path).ok_or_else(|| format!("{name} is unreadable"))?;
    let mut record = Record::parse(&text).map_err(|why| format!("{name}: {why}"))?;
    let base = &exercise.base;
    if (record.run.as_str(), record.cycle) != (base.run.as_str(), base.cycle) {
        return Err(format!(
            "{name}: the boundary record names another run or cycle than this cell's"
        ));
    }
    if let (Excluded::Preempt(preempt), Some((open, ledger))) =
        (&mut record.excluded, &exercise.peer)
    {
        // One read of the peer's ledger gives its opening and its whole digest. The rows that the rules judge come from the
        // read of [`peer`](super::commands::peer), and the whole digest holds the two to one file.
        let read = super::commands::peer(exercise)?;
        let (_, whole) = read.ok_or_else(|| format!("{name}: no peer's ledger"))?;
        let (rows, closing) = preempt::opened(ledger, &preempt.pending)
            .map_err(|error| format!("{name}: the peer's ledger: {:?}", error.kind()))?;
        let last = record.last_acknowledged.as_ref();
        let marked = last.map_or(Some(0), |last| last.seq.checked_add(1));
        if rows.is_none() || rows != marked || closing != whole {
            return Err(format!(
                "{name}: pending: the peer's ledger does not open with those bytes, or last_seq is not their last row"
            ));
        }
        if preempt
            .ledger
            .as_ref()
            .is_some_and(|closed| *closed != whole)
        {
            return Err(format!(
                "{name}: ledger: the peer's ledger is another file than the one the former's probe closed"
            ));
        }
        preempt.beside = preempt::Beside::of(open);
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

/// `regular` opens the ledger at `path`, follows no link at its name and waits on nothing. It returns the length that it held to a ledger's size.
///
/// # Errors
///
/// The failure of the open, an entry that is no regular file and a file past a ledger's size.
fn regular(path: &std::path::Path) -> std::io::Result<(std::fs::File, u64)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    match meta.is_file() && meta.len() <= super::ledger::MAX_LEDGER {
        true => Ok((file, meta.len())),
        false => Err(std::io::ErrorKind::InvalidData.into()),
    }
}

/// `closed` is the length of the ledger at `path` and the SHA-256 of that many of its first bytes. A row that a writer appends behind the look at the length is no part of the reading.
///
/// # Errors
///
/// As [`regular`], the failure of a read and a file that is cut short below the length.
#[cfg(test)]
pub(crate) fn closed(path: &std::path::Path) -> std::io::Result<(u64, String)> {
    use std::os::unix::fs::FileExt;
    let (file, bytes) = regular(path)?;
    let read = |block: &mut [u8], at: u64| file.read_at(block, at);
    Ok((bytes, super::tools::sha256_read_at(read, bytes)?))
}

pub(crate) fn boundary<'r>(
    record: &'r Record,
    base: &Base,
    (last, open): (u64, &Opening),
    peer: Option<(&Ledger, &(u64, String))>,
) -> Result<Boundary<'r>, String> {
    let name = Reader::name(BOUNDARY);
    let named = |why: String| format!("{name}: {why}");
    let cell = instance().ok_or_else(|| named("this host's instance ID is unread".to_owned()))?;
    record.armed(&base.state, last).map_err(named)?;
    let mut session = record.former.1;
    let ledger = match &record.excluded {
        Excluded::Listing { ledger, .. } => ledger,
        // The rules judge the former by its own open here ([`preempt::Beside`]).
        Excluded::Preempt(Preempt { ledger, beside, .. }) => {
            session = beside.session.unwrap_or(session);
            ledger
        }
        Excluded::Refused { volume, probe, .. } => {
            let judged = (base.state.as_path(), last);
            return record.alone(&cell, judged, (volume, probe)).map_err(named);
        }
    };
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
        if Some(read) != ledger.as_ref() {
            return Err(named(
                "the peer's ledger is another file than the one the former's probe closed, by its length or its SHA-256"
                    .to_owned(),
            ));
        }
        record.stated(former).map_err(named)?;
    }
    let takeover = record.takeover(store, session).map_err(named)?;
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
