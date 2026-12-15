//! A judge decides on a run record that [`Evidence::check`] accepted, and reads each copied campaign
//! record through a reader that refuses a form no sweep writes.

use std::rc::Rc;

use crate::json::{Integer, Object, Text, Value};
use crate::text::{try_format, try_text};

use super::evidence::Evidence;
use super::forms::{try_row_digest, try_same, try_without_wall_clock};
use super::rows::{is_digest, is_name, push_name};
use super::values::{
    equals, fault, held, is_text, member, object, string, try_cut, try_named, try_quoted,
    try_shown, whole,
};
use super::{INCOMPLETE, INVALID, Verdict, WALL_CLOCK_KEYS, stamp};

fn invalid(detail: Text) -> Verdict {
    Verdict::new(INVALID, detail)
}

/// The interpreter's limit of nested calls.
const CALLS: usize = 1000;

/// `walked` gives the class and words of the `RecursionError` that the script's recursive
/// `without_wall_clock` raises on `value` at call depth `depth`, or `None` when the interpreter
/// walks the value. Each call takes one more call for its type test, and each array or object puts
/// its members two calls deeper. The members of an object stand in the document's order, and
/// `walked` skips members named in [`WALL_CLOCK_KEYS`].
fn walked(value: &Value, depth: usize) -> Option<&'static str> {
    if depth > CALLS {
        return Some("RecursionError: maximum recursion depth exceeded");
    }
    if depth == CALLS {
        return Some(
            "RecursionError: maximum recursion depth exceeded while calling a Python object",
        );
    }
    match value {
        Value::Array(items) => items.iter().find_map(|item| walked(item, depth + 2)),
        Value::Object(members) => members
            .iter()
            .filter(|(name, _)| !WALL_CLOCK_KEYS.iter().any(|clock| *name == *clock))
            .find_map(|(_, member)| walked(member, depth + 2)),
        _ => None,
    }
}

/// `recorded_exit` returns the sweep's recorded exit where it is the integer 0 or 1.
///
/// # Errors
///
/// `recorded_exit` returns `INCOMPLETE` for the integer 3, where another sweep held the root, for the
/// integer 4, a held record, and for a negative integer, a sweep that a signal ended. It returns
/// `INVALID` for every other value, including integer 2 (refused input) and any value that is no JSON
/// integer.
pub fn recorded_exit(evidence: &Evidence) -> Result<u8, Verdict> {
    let code = evidence.field("sweep_exit")?;
    let exit = whole(code)
        .map(|n| try_format(format_args!("{n}")))
        .transpose()?;
    match exit.as_deref() {
        Some("0") => Ok(0),
        Some("1") => Ok(1),
        Some(exit @ ("3" | "4")) => {
            let rule = ", so the root's records are no complete sweep";
            Err(Verdict::new(
                INCOMPLETE,
                try_text!("campaign sweep exited ", exit, rule)?,
            ))
        }
        Some(exit) if exit.starts_with('-') => {
            let detail = try_text!("campaign sweep was ended by signal ", exit[1..])?;
            Err(Verdict::new(INCOMPLETE, detail))
        }
        _ => {
            let rule = ": it refused its arguments or an input record";
            Err(invalid(try_text!(
                "campaign sweep exited ",
                try_shown(code)?,
                rule
            )?))
        }
    }
}

impl Evidence {
    pub fn profiles(&self) -> Vec<String> {
        self.profile_names().map(str::to_owned).collect()
    }

    fn profile_names(&self) -> impl Iterator<Item = &str> {
        let listed = match self.header("profiles") {
            Value::Array(items) => items.as_slice(),
            _ => &[],
        };
        listed.iter().filter_map(string).filter_map(Text::to_str)
    }

    pub fn try_profiles(&self) -> Result<Vec<String>, Verdict> {
        let mut names = Vec::new();
        for name in self.profile_names() {
            push_name(&mut names, name)?;
        }
        Ok(names)
    }

    pub fn live(&self) -> bool {
        is_text(self.header("mode"), "live")
    }

    pub fn defect(&self) -> Text {
        string(self.header("defect")).cloned().unwrap_or_default()
    }

    pub fn try_defect(&self) -> Result<Text, Verdict> {
        Ok(string(self.header("defect"))
            .map(Text::try_clone)
            .transpose()?
            .unwrap_or_default())
    }

    /// `check` holds the run record to its form, to a run that ended by itself, to the scenario row as
    /// it stands, to each command's recorded exit, to an emptied confirm dispatch and to one digest of
    /// the campaign binary before the first command and after the last, in that order. `scenario` is
    /// the ledger row that the caller resolved from the record's `scenario`.
    ///
    /// # Errors
    ///
    /// `check` returns the verdict of the first rule that fails: `INCOMPLETE` for a run that is not
    /// marked complete or was stopped, or whose sweep exit [`recorded_exit`] calls incomplete, and
    /// `INVALID` for every other one.
    pub fn check(&self, scenario: &Object) -> Result<(), Verdict> {
        if let Some(problem) = &self.problem {
            return Err(problem.try_clone()?);
        }
        let get = |key: &str| self.field(key);
        let named_run = |value: &Value| string(value).is_some_and(|text| text == self.name());
        if !named_run(self.header("run_id")) {
            let (id, name) = (try_shown(self.header("run_id"))?, try_quoted(self.name())?);
            return Err(invalid(try_text!(
                "run.json names run ",
                id,
                " and sits in ",
                name
            )?));
        }
        let filled = |v: &Value| string(v).is_some_and(|text| !text.is_empty());
        let (mode, defect) = (self.header("mode"), string(self.header("defect")));
        let listed = |value: &Value| match value {
            Value::Array(items) => {
                let name = |item| string(item).and_then(Text::to_str).is_some_and(is_name);
                !items.is_empty() && items.iter().all(name)
            }
            _ => false,
        };
        let fields = [
            ("schema 1", equals(get("schema")?, 1)),
            ("scenario", filled(self.header("scenario"))),
            (
                "system_build",
                string(self.header("system_build")).is_some_and(is_digest),
            ),
            ("campaign, which is the run id", named_run(get("campaign")?)),
            (
                "mode, live or control",
                is_text(mode, "live") || is_text(mode, "control"),
            ),
            (
                "defect",
                defect.is_some_and(|text| text.is_empty() || text.to_str().is_some_and(is_name)),
            ),
            (
                "harness",
                object(self.header("harness")).is_some_and(|map| !map.is_empty()),
            ),
            ("started", stamp(self.header("started"))),
            ("counts", object(get("counts")?).is_some()),
            ("profiles", listed(self.header("profiles"))),
        ];
        if let Some((missing, _)) = fields.iter().find(|(_, present)| !present) {
            return Err(invalid(try_text!("run.json lacks its ", *missing)?));
        }
        let defect = self.try_defect()?;
        if self.live() != defect.is_empty() {
            let rule = "; a live run names no defect and a control names one";
            let mode = try_named(mode)?;
            let detail = try_text!(
                "run.json records mode ",
                mode,
                " with the defect ",
                try_quoted(&defect)?,
                rule
            )?;
            return Err(invalid(detail));
        }
        if *get("complete")? != Value::Bool(true) {
            let detail = "run.json does not mark the run complete: campaign sweep did not return by \
                          itself or the evidence was not written";
            return Err(Verdict::new(INCOMPLETE, detail));
        }
        let (fired, signal) = (get("deadline_fired")?, get("signal")?);
        if *fired != Value::Bool(false) || *signal != Value::Null {
            let (fired, signal) = (try_shown(fired)?, try_shown(signal)?);
            let detail = try_text!(
                "the run was stopped: deadline fired ",
                fired,
                ", signal ",
                signal
            )?;
            return Err(Verdict::new(INCOMPLETE, detail));
        }
        recorded_exit(self)?;
        if !is_text(get("scenario_row")?, &try_row_digest(scenario)?) {
            let detail = "the scenario row differs from the row the run started with";
            return Err(Verdict::new(INVALID, detail));
        }
        let commands = [
            ("sim capabilities", "listing_exit"),
            ("sweep-status", "status_exit"),
            ("confirm", "confirm_exit"),
            ("findings", "findings_exit"),
        ];
        let failed = "run.json marks the run complete and ";
        for (name, key) in commands {
            let code = get(key)?;
            if !equals(code, 0) {
                let exit = try_shown(code)?;
                return Err(invalid(try_text!(
                    failed,
                    "campaign ",
                    name,
                    " exited ",
                    exit
                )?));
            }
        }
        let dispatch = get("confirm_dispatch")?;
        if !is_text(dispatch, "queue_empty") {
            let dispatch = try_shown(dispatch)?;
            return Err(invalid(try_text!(
                failed,
                "campaign confirm reported dispatch ",
                dispatch
            )?));
        }
        let binary = get("campaign_binary")?;
        let first = string(member(binary, "sha256")).filter(|text| is_digest(text));
        let after = |key| string(member(binary, key));
        if first.is_none()
            || after("sha256_after") != first
            || after("source_sha256_after") != first
        {
            let rule =
                "the campaign binary hashed otherwise after the last command than before the first";
            return Err(invalid(try_text!(failed, rule)?));
        }
        Ok(())
    }

    /// `status` is the copied sweep status with the wall-clock members removed at every depth.
    ///
    /// # Errors
    ///
    /// `status` returns `INVALID` if the copy is absent or unreadable, names no campaign or no profiles
    /// object, or names another campaign or other counts than the run record.
    pub fn status(&mut self) -> Result<Object, Verdict> {
        if let Some(status) = &self.status {
            return Ok(status.try_clone()?);
        }
        let exit = try_shown(self.field("status_exit")?)?;
        let refusal = try_cut(&try_named(self.field("status_refusal")?)?, 200)?;
        let rule = "the run has no sweep-status.json; campaign sweep-status exited ";
        let reason = try_text!(rule, exit, ": ", refusal)?;
        let read = self.json("sweep-status.json", INVALID, &reason)?;
        if object(held(&read, "profiles")).is_none() || string(held(&read, "campaign")).is_none() {
            let detail = "sweep-status.json is unreadable: it names no campaign and no profiles";
            return Err(Verdict::new(INVALID, detail));
        }
        let mut status = Object::new();
        for (key, value) in read.iter() {
            if !WALL_CLOCK_KEYS.iter().any(|clock| *key == *clock) {
                if let Some(raised) = walked(value, self.frames.status + 2) {
                    return Err(fault(raised));
                }
                status.try_insert(key.try_clone()?, try_without_wall_clock(value)?)?;
            }
        }
        let (campaign, counts) = (held(&status, "campaign"), held(&status, "counts"));
        let (swept, set) = (self.field("campaign")?, self.field("counts")?);
        if campaign != swept || !try_same(counts, set)? {
            let detail = try_text!(
                "the status names campaign ",
                try_shown(campaign)?,
                " with counts ",
                try_shown(counts)?,
                ", and the run swept ",
                try_shown(swept)?,
                " with ",
                try_shown(set)?
            )?;
            return Err(invalid(detail));
        }
        Ok(status)
    }

    /// # Errors
    ///
    /// `suspects` returns `INVALID` if the copied suspect list is unreadable or holds a line that is no
    /// object with the strings `key`, `profile` and `class` and the nonnegative integers `run` and
    /// `seed`.
    pub fn suspects(&mut self) -> Result<Rc<Vec<Value>>, Verdict> {
        let records = self.lines("suspects.jsonl")?;
        let zero = Integer::from(0u64);
        let formed = |record: &Value| {
            let texts = ["key", "profile", "class"];
            let numbers = ["run", "seed"];
            object(record).is_some_and(|line| {
                texts.iter().all(|key| string(held(line, key)).is_some())
                    && numbers
                        .iter()
                        .all(|key| whole(held(line, key)).is_some_and(|number| *number >= zero))
            })
        };
        if let Some(record) = records.iter().find(|record| !formed(record)) {
            let rule = "suspects.jsonl holds a line without its key, profile, class, run or seed: ";
            return Err(invalid(try_text!(rule, try_cut(&try_named(record)?, 80)?)?));
        }
        Ok(records)
    }

    /// `findings` gives the rows of the copied findings, each with a nonempty string `id` and in the
    /// verified form (no member `held`, an object `verified` with a string `kind`, and the booleans
    /// `resolved` and `blocker`) or the held form (no member `verified`, the strings `held` and
    /// `held_code`, and `blocker` true). A verified row and a held row may share an id.
    ///
    /// # Errors
    ///
    /// `findings` returns `INVALID` if the copy is absent or unreadable, holds no list of objects, or
    /// holds a row without a string id, in neither form, or with the form and id of an earlier row.
    pub fn findings(&mut self) -> Result<Vec<Value>, Verdict> {
        let exits = (
            try_shown(self.field("confirm_exit")?)?,
            try_shown(self.field("findings_exit")?)?,
        );
        let reason = try_text!(
            "the run has no findings.json; campaign confirm exited ",
            exits.0,
            " and campaign findings exited ",
            exits.1
        )?;
        let read = self.json("findings.json", INVALID, &reason)?;
        let rows = match held(&read, "findings") {
            Value::Array(rows) if rows.iter().all(|row| object(row).is_some()) => Some(rows),
            _ => None,
        };
        let Some(rows) = rows else {
            let detail = "findings.json holds no list of findings";
            return Err(Verdict::new(INVALID, detail));
        };
        let mut seen = std::collections::HashSet::new();
        for row in rows.iter().filter_map(object) {
            let Some(id) = string(held(row, "id")).filter(|id| !id.is_empty()) else {
                let detail = "findings.json holds a finding without its id";
                return Err(Verdict::new(INVALID, detail));
            };
            let flag = |key| matches!(held(row, key), Value::Bool(_));
            let text_at = |key| string(held(row, key)).is_some();
            let verified = held(row, "verified");
            let kind = string(member(verified, "kind")).is_some();
            let quoted = try_quoted(&try_cut(id, 80)?)?;
            let form = if object(verified).is_some()
                && row.get("held").is_none()
                && kind
                && flag("resolved")
                && flag("blocker")
            {
                "verified"
            } else if row.get("verified").is_none()
                && text_at("held")
                && text_at("held_code")
                && *held(row, "blocker") == Value::Bool(true)
            {
                "held"
            } else {
                let rule = " in neither the verified nor the held form";
                return Err(invalid(try_text!(
                    "findings.json holds the finding ",
                    quoted,
                    rule
                )?));
            };
            seen.try_reserve(1)?;
            if !seen.insert((form, id)) {
                let detail = try_text!("findings.json holds two ", form, " findings ", quoted)?;
                return Err(invalid(detail));
            }
        }
        let mut found = Vec::new();
        found.try_reserve_exact(rows.len())?;
        for row in rows {
            found.push(row.try_clone()?);
        }
        Ok(found)
    }

    /// # Errors
    ///
    /// `history` returns `INVALID` if the history file is unreadable or its lines do not name each
    /// swept profile exactly once.
    pub fn history(&mut self) -> Result<History, Verdict> {
        let lines = self.lines("history.jsonl")?;
        let mut order = Vec::new();
        order.try_reserve_exact(lines.len())?;
        let invalid = || {
            Verdict::new(
                INVALID,
                "history.jsonl does not hold one line for each swept profile",
            )
        };
        for (index, value) in lines.iter().enumerate() {
            if string(member(value, "profile"))
                .and_then(Text::to_str)
                .is_none()
            {
                return Err(invalid());
            }
            order.push(index);
        }
        order.sort_unstable_by_key(|&index| history_name(&lines[index]));
        let mut swept = self.try_profiles()?;
        swept.sort_unstable();
        swept.dedup();
        if !order
            .iter()
            .map(|&index| history_name(&lines[index]))
            .eq(swept.iter().map(String::as_str))
        {
            return Err(invalid());
        }
        Ok(History { lines, order })
    }
}

fn history_name(line: &Value) -> &str {
    string(member(line, "profile"))
        .and_then(Text::to_str)
        .expect("a checked history profile")
}

/// A run's cached history lines indexed by their distinct profile names in ascending order.
#[derive(Debug)]
pub struct History {
    lines: Rc<Vec<Value>>,
    order: Vec<usize>,
}

impl History {
    pub fn get(&self, profile: &str) -> Option<&Object> {
        let at = self
            .order
            .binary_search_by(|&line| history_name(&self.lines[line]).cmp(profile))
            .ok()?;
        object(&self.lines[self.order[at]])
    }

    pub fn contains_key(&self, profile: &str) -> bool {
        self.get(profile).is_some()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Object)> {
        self.order.iter().map(|&index| {
            let line = &self.lines[index];
            (
                history_name(line),
                object(line).expect("a checked history line"),
            )
        })
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
