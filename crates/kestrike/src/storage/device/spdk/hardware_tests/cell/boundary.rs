//! `check` reads the takeover boundary from `cell-boundary.<ordinal>` and passes it to the rules.

use serde_json::Value;

use super::exercise::{Exercise, GATED_SUCCESSOR, opening, ordinals};
use super::inputs::{Base, Reader};
use super::ledger::Ledger;
use super::ops::{Op, Outcome};
use super::owner::Opened;
use super::rules::{Boundary, Cell, Composition, Event, Opening, Stood, Store, Takeover, Tenure};
use super::state;

pub(crate) const BOUNDARY: &str = "BOUNDARY";
pub(crate) const INVALIDATED: &str = "INVALIDATED";
/// `LIMITS` are the record's limit words: the successor opened a copy of the former's store, the harness detached the former and read the listings, and each store had one writer at a time.
pub(crate) const LIMITS: [&str; 3] = ["store-carried", "zone-loop-played", "one-store-writer"];
/// In a refused record, `store-copied` identifies the copied store, `provider-answer-stated` marks the provider response as caller-reported, and `volume-record-laid` records placement of the volume record.
pub(crate) const REFUSED_LIMITS: [&str; 3] = [
    "store-copied",
    "provider-answer-stated",
    "volume-record-laid",
];
pub(crate) const PROVIDER_CODE: &str = "VolumeInUse";
pub(crate) const PRODUCT_REFUSAL: &str = "SingleReach";
pub(crate) const UNMARKED: &str = "KESTRIKE_CELL_BOUNDARY: unset: a successor under the gated owner is judged by its takeover boundary";
const MEMBERS: usize = 13;
const REFUSED_MEMBERS: usize = MEMBERS - 1;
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

/// `former` and `successor` pair each cell's instance ID with its open's session. The successor's session is `None` until `probe` records it. `at` holds the instants of the two listings.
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Excluded {
    Listing { detached: String, at: [String; 2] },
    Refused { asked: String },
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
    let detached = timed(object.get("detached"), "detached")?;
    let at = match object
        .get("at")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([first, second]) => [timed(Some(first), "at")?, timed(Some(second), "at")?],
        _ => return Err(refused("at")),
    };
    if !(detached < at[0] && at[0] < at[1]) {
        return Err(refused(
            "instants: the detach, the first listing and the second rise",
        ));
    }
    Ok(Excluded::Listing { detached, at })
}

fn kept_out(object: &serde_json::Map<String, Value>) -> Result<Excluded, String> {
    let stated = || {
        refused(
            "refusals: the provider's code VolumeInUse with its instant, and the product's variant SingleReach",
        )
    };
    let refusals = (object.get("refusals").and_then(Value::as_object))
        .filter(|refusals| refusals.len() == 2)
        .ok_or_else(stated)?;
    let provider = (refusals.get("provider").and_then(Value::as_object))
        .filter(|provider| provider.len() == 2)
        .ok_or_else(stated)?;
    let word = |value: Option<&Value>, fixed: &str| value.and_then(Value::as_str) == Some(fixed);
    if !word(provider.get("code"), PROVIDER_CODE) || !word(refusals.get("product"), PRODUCT_REFUSAL)
    {
        return Err(stated());
    }
    let asked = timed(provider.get("at"), "refusals")?;
    Ok(Excluded::Refused { asked })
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
        let form = match (word("excluded_by"), word("store")) {
            (Some("listing"), Some("carried")) => Some((MEMBERS, &LIMITS)),
            (Some("refused"), Some("one-host")) => Some((REFUSED_MEMBERS, &REFUSED_LIMITS)),
            _ => None,
        };
        let limited = |limits: &[&str; 3]| {
            let limits: Vec<Value> = limits.iter().map(|limit| Value::from(*limit)).collect();
            object.get("limits") == Some(&Value::from(limits))
        };
        let Some((members, _)) = form.filter(|(_, limits)| limited(limits)) else {
            return Err(refused("excluded_by, store or limits"));
        };
        if object.len() != members + usize::from(silent.is_some()) {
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
        let excluded = match members {
            MEMBERS => listed(object)?,
            _ => kept_out(object)?,
        };
        let taken = matches!(excluded, Excluded::Listing { .. });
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
        let invalidated = pairs(object.get("invalidated"), "invalidated")?;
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
        let unasked = replies.is_empty() && silent.is_none();
        let worded = match (taken, successor.1.is_some()) {
            (true, false) => unasked,
            (true, true) => whole != silent.is_some(),
            (false, _) => unasked || whole != silent.is_some(),
        };
        if !worded {
            return Err(refused(
                "silent: it stands where a probed record holds fewer than two replies, and nowhere else",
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
            "invalidated": self.invalidated,
            "replies": replies,
        });
        match &self.excluded {
            Excluded::Listing { detached, at } => {
                value["detached"] = detached.as_str().into();
                value["at"] = serde_json::json!(at);
                value["excluded_by"] = "listing".into();
                value["store"] = "carried".into();
                value["limits"] = serde_json::json!(LIMITS);
            }
            Excluded::Refused { asked } => {
                value["refusals"] = serde_json::json!({
                    "provider": {"code": PROVIDER_CODE, "at": asked},
                    "product": PRODUCT_REFUSAL,
                });
                value["excluded_by"] = "refused".into();
                value["store"] = "one-host".into();
                value["limits"] = serde_json::json!(REFUSED_LIMITS);
            }
        }
        if let Some(silent) = self.silent {
            value["silent"] = silent.word().into();
        }
        format!("{value}\n")
    }

    /// `taken_over` is true for a listing record, whose successor opened the former owner's store.
    pub(crate) fn taken_over(&self) -> bool {
        matches!(self.excluded, Excluded::Listing { .. })
    }

    /// `alone` builds the refused successor's boundary on the former owner's `cell`, using `state` as the state directory.
    ///
    /// # Errors
    ///
    /// `alone` returns `Err` if `cell` is not the record's former cell, if the record holds no reply and no `silent`, or if `single_reach` fails or returns `false` for `state`.
    fn alone(&self, cell: &str, state: &std::path::Path) -> Result<Boundary<'_>, String> {
        if cell != self.former.0 {
            return Err(
                "the boundary record of a refused successor names another former cell than this host"
                    .to_owned(),
            );
        }
        if self.replies.is_empty() && self.silent.is_none() {
            return Err(
                "the boundary record holds no reply of the former owner: its probe has not run"
                    .to_owned(),
            );
        }
        if !super::binding::single_reach(state)? {
            return Err(
                "the boundary record states a refused successor over a volume of shared reach"
                    .to_owned(),
            );
        }
        let last_seq = self.last_acknowledged.as_ref().map(|last| last.seq);
        let silent = self.silent.is_some();
        Ok(Boundary::refused(
            self.former.1,
            last_seq,
            &self.replies,
            silent,
        ))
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
            last_seq: self.last_acknowledged.as_ref().map(|last| last.seq),
            replies: &self.replies,
            store,
            silent: self.silent.is_some(),
        })
    }

    fn stated(&self, former: &Ledger) -> Result<(), String> {
        let Some(last) = &self.last_acknowledged else {
            return Ok(());
        };
        let marked = usize::try_from(last.seq).ok();
        let Some(line) = marked.and_then(|at| former.lines.get(at)) else {
            return Ok(());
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

pub(crate) fn boundary<'r>(
    record: &'r Record,
    base: &Base,
    (last, open): (u64, &Opening),
    peer: Option<&Ledger>,
) -> Result<Boundary<'r>, String> {
    let name = Reader::name(BOUNDARY);
    let named = |why: String| format!("{name}: {why}");
    let cell = instance().ok_or_else(|| named("this host's instance ID is unread".to_owned()))?;
    if !record.taken_over() {
        return record.alone(&cell, &base.state).map_err(named);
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
    if let Some(former) = peer.filter(|_| succeeding) {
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
