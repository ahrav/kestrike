//! [`measure`] builds the comparison section of a campaign that declares a contrast, with its A/A and
//! calibration-drift controls. It reads each position's evidence file through [`evidence_problem`], and
//! [`calibrate`] reads the calibration's.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use super::bound::{
    Control, Sets, Stratum, aa_control, fault, index, inputs, member_bound, member_keys, object,
    outcome_keys, texts,
};
use super::calibration::calibrate;
use super::level::level;
use super::records::evidence_problem;
use super::vocabulary::{CLASSES, COLD, DERIVED, SETS};
use crate::hit_gate::{Counts, Refusal, schedule};
use crate::json::{Integer, Object, Value};
use crate::python::{equal, len, repr, str_of, truthy};
use crate::text::{Text, text};

const ONE_BUILD: &str = "the baseline is the campaign's own revision, so both arms run one build and no \
                         bound is a revision effect";

const NULL_SET: &str = SETS[0];

const HELD_OUT: &str = SETS[2];

const UNFIXED: &str = "the statistics version declares no comparison strata, so the per-tail level has no fixed family";

/// `Groups` maps each `(class, posture, set)` key to its blocks in campaign order.
type Groups<'a> = BTreeMap<(&'a Text, &'a Text, &'a Text), Vec<&'a Value>>;

/// The derived controls of a comparison section, each under its name of [`DERIVED`] in that order.
pub type Derived = [(&'static str, Control); 2];

/// `measure` returns the comparison section of `campaign` and its derived controls, `aa` and
/// `calibration-drift`, in the order of [`DERIVED`].
///
/// The caller passes a `campaign` that [`check_shape`](super::check_shape) admits and that holds
/// `revision` and `contrast`; as `seed` the id [`campaign_id`](super::campaign_id) derives from the
/// records' pins, the campaign's revision and baseline and, under a policy version whose id takes
/// the target, the class, the field and the projected stratum of the target's cell key, whatever the
/// campaign's own `campaign` member holds; as `hosts` the object
/// [`admit_hosts`](super::admit_hosts) returns; `frame`,
/// `statistics` and `policy` as records that passed their whole check; and `established`, which is
/// false where the campaign's baseline is unestablished, its commit having failed the check that
/// `report` makes of it ahead of the call, and true for every other campaign, one with no baseline
/// among them.
///
/// Block `i` of the `n` blocks of one set, class and posture takes as its seeded order the arms of slots
/// `4i` to `4i + 3` of [`schedule`] under `seed` and the cell (set, class, posture), with no null block,
/// `n` blocks and one repeat. A block is usable when its class is one of [`CLASSES`], a class contrast
/// runs [`COLD`] only in its null set, its `order` is the seeded order, its positions' arms spell its own
/// `order`, `hosts` admits every host of the block, and each position names a run and an evidence
/// digest that no other position names and evidence that [`evidence_problem`] accepts. The evidence
/// check runs for every position of every block, a position whose run or digest another position names
/// included, so a file that two positions name is read once for each. A usable block on a host whose
/// `clock` is `untrusted` is degraded.
///
/// The strata are the pairs of class and posture of [`CLASSES`] among the groups, in sorted order.
/// Each takes one [`member_bound`] for every key of [`member_keys`]. Its tail is the per-tail level of
/// [`level`] over the number of declared `comparison_strata`, or over the number of strata where the
/// statistics declare none or an empty list, and at least 1; then over the length of the field's
/// `levels` where `levels` is truthy, and over 1 where it is absent or falsy.
///
/// The section holds, in this order, `contrast`, `revision`, `baseline` (null where the campaign holds
/// none), `blocks` (each group's count of blocks, usable or not, under `class/posture/set`),
/// `calibration`, `bounds` (each stratum's entries by class, posture and key) and `reasons`: the
/// one-build reason where the baseline equals the revision as the campaign writes them and `established`
/// holds, each failed check of each block in group
/// order, then the outcome keys that no contrast reads. Two written arms that are equal are one
/// commit id and one patch digest, so the baseline's check answers for both; where `established` is
/// false the reasons of the ids stand in the receipt in that reason's place, and the section
/// names both arms as written. The family reason and a stratum's pooled reason
/// stand in the reasons of each of its entries, ahead of the member's input reasons. Each group's count
/// enters `blocks` through [`Object::insert`], which compares the key with every member before it, so
/// building `blocks` takes quadratic time in the number of groups.
///
/// # Errors
///
/// `measure` returns a fault where `campaign` holds no `revision` or no `contrast`, where the seed or
/// the set, class or posture of a group holds a lone surrogate as that group's schedule is built, where
/// a block without a failed check names a set outside [`SETS`], and where a member it reads is absent
/// or of a type outside the campaign's shape. It passes on each fault of [`evidence_problem`],
/// [`calibrate`], [`level`], [`member_keys`], [`outcome_keys`], [`inputs`], [`member_bound`] and
/// [`aa_control`]. It also returns a fault where the statistics' `comparison_strata` is neither
/// null nor a list of texts.
pub fn measure(
    campaign: &Value,
    seed: &Text,
    hosts: &Object,
    frame: &Value,
    statistics: &Value,
    policy: &Value,
    established: bool,
) -> Result<(Object, Derived), Refusal> {
    let members = object(campaign, "campaign")?;
    let blocks: &[Value] = match members.get("blocks") {
        None => &[],
        Some(blocks) => list(blocks, "campaign's blocks")?,
    };
    let revision = index(campaign, "campaign", "revision")?;
    let contrast = index(campaign, "campaign", "contrast")?;
    let baseline = members.get("baseline");
    let mut reasons = Vec::new();
    if established && equal(baseline.unwrap_or(&Value::Null), revision) {
        reasons.push(Text::from(ONE_BUILD));
    }
    let mut runs: BTreeMap<&Text, usize> = BTreeMap::new();
    let mut files: BTreeMap<&Text, usize> = BTreeMap::new();
    let mut groups: Groups<'_> = BTreeMap::new();
    for block in blocks {
        for position in positions(block)? {
            *runs.entry(run_of(position)?).or_default() += 1;
            *files.entry(digest_of(position)?).or_default() += 1;
        }
        let key = (
            word(index(block, "block", "class")?, "block's class")?,
            word(index(block, "block", "posture")?, "block's posture")?,
            word(index(block, "block", "set")?, "block's set")?,
        );
        groups.entry(key).or_default().push(block);
    }
    let usable = judge_blocks(
        &groups,
        seed,
        contrast,
        hosts,
        (&runs, &files),
        &mut reasons,
    )?;
    let mut reads: BTreeMap<&Text, BTreeSet<Text>> = BTreeMap::new();
    let mut named = BTreeSet::new();
    for block in blocks {
        let class = index(block, "block", "class")?;
        let key = word(class, "block's class")?;
        let read = match reads.entry(key) {
            Entry::Occupied(read) => read.into_mut(),
            Entry::Vacant(slot) => {
                slot.insert(member_keys(frame, class, contrast)?.into_iter().collect())
            }
        };
        for position in positions(block)? {
            let fields = index(frame, "frame", "fields")?;
            let keys = outcome_keys(fields, index(position, "position", "outcomes")?)?;
            named.extend(keys.difference(read).cloned());
        }
    }
    if !named.is_empty() {
        let named: Vec<Text> = named.into_iter().collect();
        reasons.push(text!(
            "block positions name ",
            repr(&texts(&named)),
            ", which no block contrast reads"
        ));
    }
    let mut block_hosts = BTreeSet::new();
    for (block, _) in usable.values().flatten().flatten() {
        block_hosts.extend(hosts_of(block)?.into_iter().cloned());
    }
    let scored: BTreeSet<Text> = files.keys().map(|&digest| digest.clone()).collect();
    let (calibration, drift) = calibrate(
        members.get("calibration"),
        index(frame, "frame", "calibration")?,
        index(statistics, "statistics", "drift_band")?,
        index(policy, "policy", "foreground_reservation")?,
        &scored,
        hosts,
        &block_hosts,
    )?;
    let horizon = index(
        index(statistics, "statistics", "horizon")?,
        "statistics' horizon",
        "blocks",
    )?;
    let power = index(
        index(statistics, "statistics", "power")?,
        "statistics' power",
        "value",
    )?;
    let strata: BTreeSet<(&Text, &Text)> = groups
        .keys()
        .filter(|(class, _, _)| known(class))
        .map(|&(class, posture, _)| (class, posture))
        .collect();
    let listed: Vec<Text> = strata
        .iter()
        .map(|(class, posture)| text!(class, "/", posture))
        .collect();
    let declared = index(statistics, "statistics", "comparison_strata")?;
    let (family, count) = if matches!(declared, Value::Null) {
        (vec![Text::from(UNFIXED)], strata.len())
    } else {
        let items = list(declared, "comparison strata")?;
        let mut sorted = items
            .iter()
            .map(|item| word(item, "declared stratum").cloned())
            .collect::<Result<Vec<_>, _>>()?;
        sorted.sort();
        let family = if sorted == listed {
            Vec::new()
        } else {
            vec![text!(
                "the campaign's strata ",
                repr(&texts(&listed)),
                " are not the declared comparison strata ",
                repr(&texts(&sorted))
            )]
        };
        let count = if items.is_empty() {
            strata.len()
        } else {
            items.len()
        };
        (family, count)
    };
    let tail = level(statistics, policy)?.1 / count.max(1) as f64;
    let empty = Sets::default();
    let mut classes: BTreeMap<&Text, Object> = BTreeMap::new();
    for &(class, posture) in &strata {
        let name = text!(class, "/", posture);
        let sets = usable.get(&(class, posture)).unwrap_or(&empty);
        let mut pools = BTreeSet::new();
        for (block, _) in sets.iter().flatten() {
            pools.insert(hosts_of(block)?.into_iter().collect::<BTreeSet<_>>());
        }
        let pooled = if pools.len() > 1 {
            vec![text!(
                name,
                "'s blocks run on ",
                pools.len(),
                " host sets, so its bounds would pool host strata"
            )]
        } else {
            Vec::new()
        };
        let held_out = Text::from(HELD_OUT);
        let supplied = groups.get(&(class, posture, &held_out)).map_or(0, Vec::len);
        let mut rows = Object::new();
        for key in member_keys(frame, &Value::String(class.clone()), contrast)? {
            let (member, at) = partition(&key);
            let field = object(index(frame, "frame", "fields")?, "frame's fields")?
                .get_text(&member)
                .ok_or_else(|| fault(text!("the frame's fields hold no ", member)))?;
            let row = object(index(policy, "policy", "outcomes")?, "policy's outcomes")?
                .get_text(&member)
                .ok_or_else(|| fault(text!("the policy's outcomes hold no ", member)))?;
            let levels = match object(field, "frame's field")?
                .get("levels")
                .filter(|levels| truthy(levels))
            {
                None => 1,
                Some(levels) => len(levels)
                    .ok_or_else(|| fault(text!("the levels of ", member, " have no length")))?,
            };
            let mut shared = family.clone();
            shared.extend(pooled.iter().cloned());
            shared.extend(inputs(&member, policy)?);
            let at = (!at.is_empty()).then_some(Value::String(at));
            let stratum = Stratum {
                horizon,
                supplied: supplied as u64,
                power,
                name: &name,
                shared: &shared,
            };
            let entry = member_bound(
                sets,
                &member,
                at.as_ref(),
                field,
                row,
                tail / levels as f64,
                &stratum,
            )?;
            rows.insert(key, Value::Object(entry));
        }
        classes
            .entry(class)
            .or_default()
            .insert(posture.clone(), Value::Object(rows));
    }
    let mut bounds = Object::new();
    for (class, postures) in classes {
        bounds.insert(class.clone(), Value::Object(postures));
    }
    let bounds = Value::Object(bounds);
    let aa = aa_control(&bounds)?;
    let mut counts = Object::new();
    for ((class, posture, set), group) in &groups {
        counts.insert(
            text!(class, "/", posture, "/", set),
            Value::Integer(Integer::from(group.len())),
        );
    }
    let mut section = Object::new();
    section.insert("contrast", contrast.clone());
    section.insert("revision", revision.clone());
    section.insert("baseline", baseline.cloned().unwrap_or(Value::Null));
    section.insert("blocks", Value::Object(counts));
    section.insert("calibration", Value::Object(calibration));
    section.insert("bounds", bounds);
    section.insert("reasons", texts(&reasons));
    let [aa_name, drift_name] = DERIVED;
    Ok((section, [(aa_name, aa), (drift_name, drift)]))
}

/// `judge_blocks` appends the failed usability checks of each block to `reasons` in group order and
/// returns the usable blocks of each class and posture, each beside whether it is degraded. Each block
/// takes the seeded order [`measure`] states. `runs` and `files` count the positions that name each run
/// and each evidence digest.
///
/// # Errors
///
/// `judge_blocks` returns a fault where a group holds more than `u32::MAX` blocks, where the seed or a
/// group's set, class or posture holds a lone surrogate as that group's schedule is built, where the
/// schedule holds other than four slots for each block of its group, where a block without a failed
/// check names a set outside [`SETS`], and where a member it reads is absent or of a type outside the
/// campaign's shape. It passes on each fault of [`evidence_problem`] and [`degraded`].
fn judge_blocks<'a>(
    groups: &Groups<'a>,
    seed: &Text,
    contrast: &Value,
    hosts: &Object,
    (runs, files): (&BTreeMap<&Text, usize>, &BTreeMap<&Text, usize>),
    reasons: &mut Vec<Text>,
) -> Result<BTreeMap<(&'a Text, &'a Text), Sets<'a>>, Refusal> {
    let class_contrast = equal(contrast, &Value::String(Text::from("class")));
    let admissions: BTreeMap<&Text, &Value> =
        hosts.iter().map(|(name, entry)| (name, entry)).collect();
    let mut usable: BTreeMap<(&'a Text, &'a Text), Sets<'a>> = BTreeMap::new();
    for (&(class, posture, set), group) in groups {
        let cell = text!(set, "/", class, "/", posture);
        let blocks = u32::try_from(group.len()).map_err(|_| {
            fault(text!(
                "the cell ",
                cell,
                " holds more blocks than a u32 counts"
            ))
        })?;
        let counts = Counts {
            null_blocks: 0,
            blocks,
            repeats: 1,
        };
        let plan = schedule(seed, [set, class, posture], counts).ok_or_else(|| {
            fault(text!(
                "the seed ",
                seed.repr(),
                " or the cell ",
                cell,
                " holds a lone surrogate"
            ))
        })?;
        let (slots, rest) = plan.as_chunks::<4>();
        if slots.len() != group.len() || !rest.is_empty() {
            return Err(fault(text!(
                "the plan of the cell ",
                cell,
                " holds ",
                plan.len(),
                " slots, not four for each of its ",
                group.len(),
                " blocks"
            )));
        }
        for (i, (&block, slots)) in group.iter().zip(slots).enumerate() {
            let name = text!(set, " block ", i, " of ", class, "/", posture);
            let order = Text::from(slots.iter().map(|slot| slot.arm.name()).collect::<String>());
            let mut faults = Vec::new();
            if !known(class) {
                faults.push(text!(name, " names no class"));
            } else if class_contrast && *set != NULL_SET && *class == COLD {
                faults.push(text!(
                    name,
                    " runs the cold control as arm B, which a class contrast keeps for a treatment"
                ));
            }
            let declared = index(block, "block", "order")?;
            if !equal(declared, &Value::String(order.clone())) {
                faults.push(text!(
                    name,
                    " runs ",
                    str_of(declared),
                    ", not its seeded order ",
                    order
                ));
            }
            let mut arms = Text::new();
            for position in positions(block)? {
                arms.push_text(word(index(position, "position", "arm")?, "position's arm")?);
            }
            if !equal(&Value::String(arms), declared) {
                faults.push(text!(
                    name,
                    " is incomplete: its positions are not one run per slot of its order"
                ));
            }
            let names = hosts_of(block)?;
            for &host in &names {
                if !admitted(&admissions, host)? {
                    faults.push(text!(name, " ran on ", host, ", which is no admitted host"));
                }
            }
            for position in positions(block)? {
                let run = run_of(position)?;
                if runs.get(run).is_some_and(|&count| count > 1) {
                    faults.push(text!(
                        name,
                        " carries run ",
                        run,
                        ", which another position also names; a stopped run is missing, never retried"
                    ));
                }
                if files
                    .get(digest_of(position)?)
                    .is_some_and(|&count| count > 1)
                {
                    faults.push(text!(
                        name,
                        " run ",
                        run,
                        " names evidence another position also names"
                    ));
                }
                let what = text!(name, " run ", run, " evidence");
                if let Err(problem) =
                    evidence_problem(index(position, "position", "evidence")?, &what)?
                {
                    faults.push(problem);
                }
            }
            if faults.is_empty() {
                let slot = SETS
                    .iter()
                    .position(|known| *set == *known)
                    .ok_or_else(|| {
                        fault(text!("the set ", set, " is none of the campaign's sets"))
                    })?;
                let degraded = degraded(&admissions, &names)?;
                usable.entry((class, posture)).or_default()[slot].push((block, degraded));
            }
            reasons.extend(faults);
        }
    }
    Ok(usable)
}

fn known(class: &Text) -> bool {
    CLASSES.iter().any(|&(known, _)| *class == known)
}

fn admitted(hosts: &BTreeMap<&Text, &Value>, host: &Text) -> Result<bool, Refusal> {
    match hosts.get(host) {
        None => Ok(false),
        Some(entry) => Ok(object(entry, "host's admission")?
            .get("admitted")
            .is_some_and(truthy)),
    }
}

/// `degraded` returns true at the first of `names`, in list order, whose `clock` in `hosts` is
/// `untrusted`, and false where none is.
///
/// # Errors
///
/// `degraded` returns a fault where `hosts` holds no entry for a host it reaches, or where that entry
/// is no object or holds no `clock`.
fn degraded(hosts: &BTreeMap<&Text, &Value>, names: &[&Text]) -> Result<bool, Refusal> {
    let untrusted = Value::String(Text::from("untrusted"));
    for &host in names {
        let entry = hosts
            .get(host)
            .ok_or_else(|| fault(text!("the hosts hold no ", host)))?;
        if equal(index(entry, "host's admission", "clock")?, &untrusted) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn list<'a>(value: &'a Value, of: &str) -> Result<&'a [Value], Refusal> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(fault(text!("the ", of, " ", repr(other), " are no list"))),
    }
}

fn positions(block: &Value) -> Result<&[Value], Refusal> {
    list(index(block, "block", "positions")?, "block's positions")
}

fn hosts_of(block: &Value) -> Result<Vec<&Text>, Refusal> {
    list(index(block, "block", "hosts")?, "block's hosts")?
        .iter()
        .map(|host| word(host, "block's host"))
        .collect()
}

fn run_of(position: &Value) -> Result<&Text, Refusal> {
    word(index(position, "position", "run")?, "position's run")
}

fn digest_of(position: &Value) -> Result<&Text, Refusal> {
    let evidence = index(position, "position", "evidence")?;
    word(
        index(evidence, "position's evidence", "sha256")?,
        "evidence digest",
    )
}

pub(super) fn word<'a>(value: &'a Value, of: &str) -> Result<&'a Text, Refusal> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(fault(text!("the ", of, " ", repr(other), " is no text"))),
    }
}

/// `partition` splits `key` at its first `/` and returns the text ahead of it and the text behind it;
/// the second is empty where `key` holds no `/`.
fn partition(key: &Text) -> (Text, Text) {
    let mut codes = key.code_points();
    let head = codes.by_ref().take_while(|&code| code != u32::from('/'));
    let head =
        Text::from_code_points(head).expect("each code point is one that `key.code_points` yields");
    let tail = Text::from_code_points(codes)
        .expect("each code point is one that `key.code_points` yields");
    (head, tail)
}

#[cfg(test)]
#[path = "measure_tests.rs"]
mod tests;
