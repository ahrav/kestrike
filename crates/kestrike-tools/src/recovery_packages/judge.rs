//! This module judges one campaign of a recovery package to its receipt.
//!
//! The judgment of [`judge`] depends on its arguments and on the files the campaign's runs name, which
//! [`admit`] reads, and [`judge`] returns the receipt. A refusal or a fault of the manifest's check, of
//! the campaign's shape or of its campaign id ends the judgment with no receipt. A refusal or a fault
//! of one repeat's admission makes that repeat `missing`, and the judgment goes on to the next run.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::packages::{HIGHEST, MANIFEST, ONE, PACKAGES, keyed_object, only, string};
use super::{KINDS, MAX_REPEATS, Refusal, Repeat, admit, check, credit, gaps};
use crate::hit_gate::binding::{got, member, object};
use crate::hit_gate::judgment::{reason, unfit_reason};
use crate::hit_gate::statistics::fault;
use crate::hit_gate::{Lane, campaign_seed, integer, safety_gaps};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::COMMIT;
use crate::python;
use crate::text::{Text, text, try_text};

/// The `envelope` member of every receipt [`judge`] returns: version 1 of the section
/// `recovery-packages`.
pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", string("recovery-packages"));
    Value::Object(envelope)
});

/// [`judge`] refuses a campaign that holds a key outside `CAMPAIGN_KEYS`; it reads an absent
/// `stopped` as no stop and an absent `safety` as `null`.
pub const CAMPAIGN_KEYS: [&str; 6] = [
    "campaign", "package", "revision", "runs", "stopped", "safety",
];

/// `campaign_id` is `package-` and the first 16 lower-case hexadecimal digits of the SHA-256 of
/// `<digest>/<package>/<revision>`.
///
/// # Errors
///
/// `campaign_id` returns a [`Kind::Fault`](super::Kind) where one of the three texts holds a lone
/// surrogate, which has no UTF-8 bytes to hash.
pub fn campaign_id(digest: &Text, package: &Text, revision: &Text) -> Result<Text, Refusal> {
    let seed = campaign_seed(digest, package, revision).ok_or_else(|| {
        fault(format!(
            "the campaign id of package {} has no digest: a text holds a lone surrogate",
            package.repr()
        ))
    })?;
    Ok(Text::from(format!("package-{seed:016x}")))
}

/// `worst` is the first by code point order of the values that start with `fail`, else the first that
/// starts with `inconclusive`, else `pass` where there is a value and each is `pass`, else
/// `inconclusive`.
#[must_use]
pub fn worst(values: &[Text]) -> Text {
    for prefix in ["fail", "inconclusive"] {
        let prefix = Text::from(prefix);
        if let Some(first) = values
            .iter()
            .filter(|value| value.starts_with(&prefix))
            .min()
        {
            return first.clone();
        }
    }
    let passed = !values.is_empty() && values.iter().all(|value| *value == "pass");
    Text::from(if passed { "pass" } else { "inconclusive" })
}

fn refused(sentence: impl Into<Text>) -> Refusal {
    Refusal::refused(sentence.into())
}

struct Run<'a> {
    repeat: &'a Integer,
    receipt: &'a Text,
}

struct Stop<'a> {
    repeat: &'a Integer,
    reason: &'a Value,
}

struct Campaign<'a> {
    whole: &'a Object,
    id: &'a Text,
    name: &'a Text,
    revision: &'a Text,
    runs: Vec<Run<'a>>,
    ran: Integer,
    stopped: Option<Stop<'a>>,
}

fn run_of(value: &Value) -> Option<Run<'_>> {
    let run = keyed_object(value, &["repeat", "receipt"])?;
    let repeat = got(run, "repeat");
    match (repeat, got(run, "receipt")) {
        (Value::Integer(number), Value::String(receipt))
            if integer(repeat, Some(&ONE), Some(&HIGHEST)) =>
        {
            Some(Run {
                repeat: number,
                receipt,
            })
        }
        _ => None,
    }
}

fn stop_of(value: &Value) -> Option<Stop<'_>> {
    let stop = keyed_object(value, &["repeat", "reason"])?;
    let repeat = got(stop, "repeat");
    match repeat {
        Value::Integer(number) if integer(repeat, Some(&ONE), None) => Some(Stop {
            repeat: number,
            reason: got(stop, "reason"),
        }),
        _ => None,
    }
}

/// `shaped` returns the first refusal of the campaign's shape, checking in turn the object and its
/// members, the revision, the count of runs, each run and the stop.
fn shaped<'a, 'p>(
    campaign: &'a Value,
    packages: &'p Object,
) -> Result<(Campaign<'a>, &'p Value), Refusal> {
    let named = match campaign {
        Value::Object(whole) if only(whole, &CAMPAIGN_KEYS) => {
            match (
                got(whole, "campaign"),
                got(whole, "package"),
                got(whole, "runs"),
            ) {
                (Value::String(id), Value::String(name), Value::Array(runs)) => packages
                    .get_text(name)
                    .map(|package| (whole, id, name, runs, package)),
                _ => None,
            }
        }
        _ => None,
    };
    let Some((whole, id, name, runs, package)) = named else {
        return Err(refused(
            "the campaign is not an object naming its id, a declared package and a runs list",
        ));
    };
    let revision = match got(whole, "revision") {
        Value::String(revision) if COMMIT.fullmatch(revision) => revision,
        _ => return Err(refused("the campaign names no 40-hex revision")),
    };
    let ran = Integer::from(runs.len());
    if ran > *HIGHEST {
        return Err(refused(format!(
            "the campaign lists {ran} runs, more than the {MAX_REPEATS} repeats a package may declare"
        )));
    }
    let runs = runs
        .iter()
        .map(run_of)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| refused("a campaign run is not {repeat, receipt}"))?;
    let stopped = match got(whole, "stopped") {
        Value::Null => None,
        value => Some(stop_of(value).ok_or_else(|| refused("the stop is not {repeat, reason}"))?),
    };
    Ok((
        Campaign {
            whole,
            id,
            name,
            revision,
            runs,
            ran,
            stopped,
        },
        package,
    ))
}

struct Tally {
    reasons: Vec<Text>,
    bound: BTreeSet<Text>,
    identity: Option<(Value, Option<String>)>,
    digests: BTreeSet<Text>,
    kinds: [Vec<Text>; KINDS.len()],
}

impl Tally {
    fn missing(&mut self, number: &Integer, stopped: Option<&Stop<'_>>) {
        if !stopped.is_some_and(|stop| stop.repeat == number) {
            self.reasons.push(text!(
                "repeat ",
                number,
                " is missing evidence and the campaign records no stop at it"
            ));
        }
        for values in &mut self.kinds {
            values.push(Text::from("inconclusive"));
        }
    }

    fn admitted(
        &mut self,
        repeat: &Repeat,
        number: &Integer,
        legs: Option<(&Text, &Text)>,
    ) -> Result<(), Refusal> {
        self.bound.extend(repeat.bound().iter().cloned());
        let identity = Value::Object(repeat.identity().clone());
        match &mut self.identity {
            None => self.identity = Some((identity, None)),
            Some((first, cached)) => {
                // Sorted keys make the key order irrelevant, and the JSON text tells an integer from a
                // float of equal value.
                let first = cached.get_or_insert_with(|| json::line_sorted(first));
                if *first != json::line_sorted(&identity) {
                    self.reasons.push(text!(
                        "repeat ",
                        number,
                        " ran on another platform row, toolchain, dependency set or build environment \
                         than the campaign's first admitted repeat"
                    ));
                }
            }
        }
        if let Some((authority, coverage)) = legs
            && (repeat.authority() != authority || repeat.coverage() != coverage)
        {
            self.reasons.push(text!(
                "repeat ",
                number,
                " recovered under authority ",
                repeat.authority(),
                " and coverage ",
                repeat.coverage(),
                ", not the declared legs ",
                authority,
                " and ",
                coverage
            ));
        }
        let evidence = [repeat.receipt_digest(), repeat.stderr_digest()];
        // Receipt and raw stderr digests share one set, so a receipt equal to an earlier repeat's
        // raw stderr counts as shared evidence.
        if evidence.iter().any(|digest| self.digests.contains(*digest)) {
            self.reasons.push(text!(
                "repeat ",
                number,
                " shares a receipt or raw stderr artifact with an earlier repeat"
            ));
        }
        self.digests.extend(evidence.into_iter().cloned());
        let verdicts = object(
            member(repeat.record(), "verdicts", "the repeat's record")?,
            "the repeat's verdicts",
        )?;
        for (kind, values) in KINDS.iter().zip(&mut self.kinds) {
            match member(verdicts, kind, "the repeat's verdicts")? {
                Value::String(verdict) => values.push(verdict.clone()),
                other => {
                    return Err(fault(format!(
                        "the repeat's verdict of {kind} is no text: {}",
                        python::repr(other)
                    )));
                }
            }
        }
        Ok(())
    }
}

fn legs_of<'a>(legs: &'a Value, path: &str) -> Result<Option<(&'a Text, &'a Text)>, Refusal> {
    let legs = match legs {
        Value::Null => return Ok(None),
        legs => object(legs, path)?,
    };
    let leg = |key: &str| match member(legs, key, path)? {
        Value::String(word) => Ok(word),
        other => Err(fault(format!(
            "{path}.{key} is no text: {}",
            python::repr(other)
        ))),
    };
    Ok(Some((leg("authority")?, leg("coverage")?)))
}

fn texts(values: &[Text]) -> Value {
    Value::Array(values.iter().cloned().map(Value::String).collect())
}

fn campaign_reasons(
    campaign: &Campaign<'_>,
    expected: &Text,
    interface: &Object,
    interface_path: &str,
) -> Result<Vec<Text>, Refusal> {
    let mut reasons = Vec::new();
    if *campaign.id != *expected {
        reasons.push(text!(
            "the campaign id is not ",
            expected,
            ", the one campaign of this manifest, package and revision"
        ));
    }
    let in_order = (campaign.runs.iter().zip(1_u64..)).all(|(run, at)| *run.repeat == at.into());
    if !in_order {
        let listed = campaign.runs.iter();
        let repeats = Value::Array(
            listed
                .map(|run| Value::Integer(run.repeat.clone()))
                .collect(),
        );
        reasons.push(text!(
            "the runs are repeats ",
            python::repr(&repeats),
            ", not 1 to ",
            campaign.ran,
            " in order, each once"
        ));
    }
    if let Some(stop) = &campaign.stopped {
        reasons.push(text!(
            "the campaign stopped at repeat ",
            stop.repeat,
            ": ",
            python::str_of(stop.reason)
        ));
        let roster = match member(interface, "stop", interface_path)? {
            Value::Array(names) => names,
            other => {
                return Err(fault(format!(
                    "{interface_path}.stop is no list: {}",
                    python::repr(other)
                )));
            }
        };
        let on_roster = roster.iter().any(|name| python::equal(name, stop.reason));
        if !on_roster {
            reasons.push(text!(
                "the stop reason ",
                python::repr(stop.reason),
                " is not on the stop roster"
            ));
        }
        if *stop.repeat != campaign.ran {
            reasons.push(text!(
                "the campaign stopped at repeat ",
                stop.repeat,
                " and ran ",
                campaign.ran
            ));
        }
    }
    let declared = member(interface, "repeats", interface_path)?;
    let ran = Value::Integer(campaign.ran.clone());
    if *declared != Value::Null && !python::equal(declared, &ran) {
        reasons.push(text!(
            "the campaign ran ",
            campaign.ran,
            " repeats, not the declared ",
            python::str_of(declared)
        ));
    }
    Ok(reasons)
}

/// `unadmitted` writes the [`reason`] of `refusal` as the member `missing` of a repeat's entry.
///
/// # Errors
///
/// For [`Refusal::unfit`] the member is built by requests that can fail, and one that finds no
/// room returns the marked fault and leaves `entry` without the member.
fn unadmitted(entry: &mut Object, refusal: &Refusal) -> Result<(), Refusal> {
    if !refusal.is_unfit() {
        entry.insert("missing", reason(refusal));
        return Ok(());
    }
    let key = try_text!("missing").map_err(|_| Refusal::unfit())?;
    entry.try_insert(key, Value::String(unfit_reason()?))?;
    Ok(())
}

/// `judge` returns the receipt of `campaign` under the manifest `document` whose bytes have SHA-256
/// `digest`, as a decoded object with `envelope` first and `verdict` last. It writes `digest`,
/// `campaign_sha256` (`null` where it is `None`) and `judge_sha256` into the receipt as given. `judge`
/// calls [`admit`] for each run with the run identity `<campaign>-<package>-r<repeat>` and `lane`.
/// `document` and `campaign` must satisfy the JSON reader's nesting limit of [`json::MAX_DEPTH`] levels.
/// [`admit`] opens each run's receipt and its two raw artifacts by name and follows a link at each
/// name, so the caller must trust every directory those paths lead through.
///
/// # Errors
///
/// `judge` returns the refusal, of either kind, that the manifest's or the campaign's shape
/// gives, and the fault of [`campaign_id`]; none of them is caught. The catch stands around
/// [`admit`] alone: a refusal or a fault of [`admit`] is that repeat's `missing`, and for the
/// fault of [`Refusal::unfit`], `judge` returns that fault where the `missing` member finds no
/// room.
pub fn judge(
    document: &Value,
    digest: &Text,
    campaign: &Value,
    lane: &Lane<'_>,
    campaign_sha256: Option<&Text>,
    judge_sha256: &Text,
) -> Result<Value, Refusal> {
    check(document)?;
    let section = member(object(document, MANIFEST)?, "packages", MANIFEST)?;
    let p = object(section, PACKAGES)?;
    let packages_path = format!("{PACKAGES}.packages");
    let packages = object(member(p, "packages", PACKAGES)?, &packages_path)?;
    let (campaign, package) = shaped(campaign, packages)?;
    let package_path = format!("{packages_path}.{}", campaign.name);
    let package = object(package, &package_path)?;
    let interface_path = format!("{PACKAGES}.interface");
    let interface = object(member(p, "interface", PACKAGES)?, &interface_path)?;
    let field = |key: &str| member(package, key, &package_path).cloned();
    let mut receipt = Object::new();
    receipt.insert("envelope", ENVELOPE.clone());
    receipt.insert("manifest_sha256", Value::String(digest.clone()));
    let campaign_digest = campaign_sha256.map_or(Value::Null, |sha| Value::String(sha.clone()));
    receipt.insert("campaign_sha256", campaign_digest);
    receipt.insert("judge_sha256", Value::String(judge_sha256.clone()));
    receipt.insert("campaign", Value::String(campaign.id.clone()));
    receipt.insert("package", Value::String(campaign.name.clone()));
    for key in ["class", "recovery", "persistence", "authority"] {
        receipt.insert(key, field(key)?);
    }
    receipt.insert("revision", Value::String(campaign.revision.clone()));
    let open = gaps(section, campaign.name)?;
    receipt.insert("open", texts(&open));
    receipt.insert("excluded", member(p, "excluded", PACKAGES)?.clone());
    receipt.insert("unrun", field("unrun")?);
    let expected = campaign_id(digest, campaign.name, campaign.revision)?;
    let mut tally = Tally {
        reasons: campaign_reasons(&campaign, &expected, interface, &interface_path)?,
        bound: BTreeSet::new(),
        identity: None,
        digests: BTreeSet::new(),
        kinds: Default::default(),
    };
    let legs_path = format!("{interface_path}.legs");
    let legs = legs_of(member(interface, "legs", &interface_path)?, &legs_path)?;
    let mut repeats = Vec::with_capacity(campaign.runs.len());
    for run in &campaign.runs {
        let id = text!(campaign.id, "-", campaign.name, "-r", run.repeat);
        let mut entry = Object::new();
        entry.insert("repeat", Value::Integer(run.repeat.clone()));
        entry.insert("run", Value::String(id.clone()));
        let admitted = admit(
            lane,
            document,
            digest,
            package,
            &id,
            run.receipt,
            campaign.revision,
        );
        match admitted {
            Err(refusal) => {
                unadmitted(&mut entry, &refusal)?;
                tally.missing(run.repeat, campaign.stopped.as_ref());
            }
            Ok(repeat) => {
                tally.admitted(&repeat, run.repeat, legs)?;
                for (key, value) in repeat.record().iter() {
                    entry.insert(key.clone(), value.clone());
                }
            }
        }
        repeats.push(Value::Object(entry));
    }
    let safety = got(campaign.whole, "safety");
    let named = got(campaign.whole, "campaign");
    let found = safety_gaps(safety, named, &tally.bound);
    tally.reasons.extend(found);
    let worsts: Vec<Text> = tally.kinds.iter().map(|values| worst(values)).collect();
    let mut verdicts = Object::new();
    for (kind, verdict) in KINDS.iter().zip(&worsts) {
        verdicts.insert(*kind, Value::String(verdict.clone()));
    }
    let credited = credit(&open, &tally.reasons, &verdicts);
    let fail = Text::from("fail");
    let failed = worsts.iter().any(|verdict| verdict.starts_with(&fail));
    let verdict = if credited {
        "pass"
    } else if failed {
        "fail"
    } else {
        "inconclusive"
    };
    let identity = tally.identity.map_or(Value::Null, |(identity, _)| identity);
    receipt.insert("identity", identity);
    receipt.insert("repeats", Value::Array(repeats));
    receipt.insert("reasons", texts(&tally.reasons));
    receipt.insert("verdicts", Value::Object(verdicts));
    receipt.insert("credited", Value::Bool(credited));
    receipt.insert("verdict", string(verdict));
    Ok(Value::Object(receipt))
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
