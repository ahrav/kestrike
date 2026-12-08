//! The checker reads the project file's lists and checks the file against the ledger and root. The
//! checker renders the readiness claim from the ledger, project file, and summaries.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use crate::chaos_contract::Checker;
use crate::chaos_contract::reads::{Refusal, read_text};
use crate::chaos_contract::values::{as_dict, as_list, get, inside, number, text, under};
use crate::json::{Object, Text, Value};
use crate::paths::{self, parent_os};
use crate::python::{equal, same, str_of, type_name};
use crate::text::{is_space, text};

/// `PROJECT_LISTS` pairs each project list key with its empty-list finding code.
pub const PROJECT_LISTS: [(&str, &str); 7] = [
    ("scope", "no-scope"),
    ("differs_from_production", "no-differences"),
    ("tools", "no-tools"),
    ("telemetry", "no-telemetry"),
    ("budgets", "no-budgets"),
    ("trusted_base", "no-trusted-base"),
    ("frozen_paths", "no-frozen-paths"),
];

/// `resolved` resolves `path` as [`paths::resolve`] does.
///
/// # Errors
///
/// `resolved` returns a `decided nothing` refusal. It reports `ValueError` for an embedded NUL,
/// `OSError` for a resolver error with an OS error code, and `RuntimeError` for other resolver errors.
pub(super) fn resolved(path: &Path) -> Result<PathBuf, Refusal> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(Refusal::failed(Text::from(
            "ValueError: embedded null byte",
        )));
    }
    paths::resolve(path).map_err(|error: io::Error| {
        let class = if error.raw_os_error().is_some() {
            "OSError: "
        } else {
            "RuntimeError: "
        };
        Refusal::failed(text!(class, error.to_string()))
    })
}

fn codes(line: &Text) -> Vec<u32> {
    line.code_points().collect()
}

fn of(codes: &[u32]) -> Text {
    Text::from_code_points(codes.iter().copied()).expect("the code points of a text")
}

/// `yaml_list` reads items under the top-level `key:` in `source`. An item requires leading
/// whitespace, `-`, whitespace, and nonblank text. After checking for a matching opener or item,
/// `yaml_list` stops at a nonblank line whose first character is neither an ASCII space nor `#` only
/// after the list has opened. When `wrapped` is `Some`, `yaml_list` appends each remaining nonblank,
/// noncomment line within the active list as `<key>: <stripped line>`.
pub fn yaml_list(source: &Text, key: &str, mut wrapped: Option<&mut Vec<Text>>) -> Vec<Text> {
    let mut items = Vec::new();
    let mut active = false;
    let opener: Vec<u32> = key.chars().map(u32::from).chain([u32::from(':')]).collect();
    for line in source.splitlines() {
        let all = codes(&line);
        let opens =
            all.starts_with(&opener) && all[opener.len()..].iter().all(|&code| is_space(code));
        let lead = all.iter().take_while(|&&code| is_space(code)).count();
        let rest = &all[lead..];
        let item = lead > 0
            && rest.first() == Some(&u32::from('-'))
            && rest[1..].first().is_some_and(|&code| is_space(code))
            && rest[1..].iter().any(|&code| !is_space(code));
        let blank = line.strip().is_empty();
        if opens {
            active = true;
        } else if active && item {
            items.push(of(&rest[1..]).strip());
        } else if active && !blank && !matches!(all.first(), Some(&0x20 | &0x23)) {
            break;
        } else if active
            && !blank
            && rest.first() != Some(&u32::from('#'))
            && let Some(wrapped) = wrapped.as_mut()
        {
            wrapped.push(text!(key, ": ", line.strip()));
        }
    }
    items
}

/// `cell` escapes existing backslashes first so the backslashes it inserts before `|` and `#` stay
/// single.
pub fn cell(value: &Value) -> Text {
    let flat = Text::join(" ", &str_of(value).split());
    [("\\", "\\\\"), ("|", "\\|"), ("#", "\\#"), ("<", "&lt;")]
        .iter()
        .fold(flat, |flat, (from, to)| {
            flat.replace(&Text::from(*from), &Text::from(*to))
        })
}

impl Checker {
    /// `project` reads the project file once, checks its lists and keeps its `frozen_paths` entries
    /// that are [`inside`] the root on the checker, and gives the file's text.
    ///
    /// # Errors
    ///
    /// `project` propagates refusals from [`read_text`] and [`Checker::relative`].
    pub fn project(&mut self) -> Result<Text, Refusal> {
        let given = self.args.project.clone().unwrap_or_default();
        let source = read_text(&given)?;
        let label = Text::from("project");
        let mut wrapped = Vec::new();
        for (key, code) in PROJECT_LISTS {
            if yaml_list(&source, key, Some(&mut wrapped)).is_empty() {
                let detail = text!("project.yaml needs at least one entry under ", key);
                self.add(Some(&label), code, detail);
            }
        }
        for line in wrapped {
            let detail = text!(
                "write each list item on one line; this line continues one: ",
                line
            );
            self.add(Some(&label), "wrapped-list-item", detail);
        }
        let mut frozen = Vec::new();
        for entry in yaml_list(&source, "frozen_paths", None) {
            if inside(&Value::String(entry.clone())) {
                frozen.push(entry);
            } else {
                let detail =
                    "a frozen path is relative to the repository root and has no `..` part";
                self.add(Some(&entry), "frozen-path-outside-root", Text::from(detail));
            }
        }
        self.frozen.clone_from(&frozen);
        if frozen.is_empty() {
            return Ok(source);
        }
        let mut judged: Vec<(Text, Object)> = self.invariants.iter().cloned().collect();
        for (ident, row) in self.scenarios.iter() {
            match judged.iter_mut().find(|(name, _)| name == ident) {
                Some(slot) => slot.1 = row.clone(),
                None => judged.push((ident.clone(), row.clone())),
            }
        }
        for (ident, row) in &judged {
            let judge = get(row, "judge");
            if !text(judge) {
                continue;
            }
            let script = str_of(judge).split().swap_remove(0);
            if inside(&Value::String(script.clone())) && !under(&script, &frozen) {
                let detail = text!(
                    script,
                    " is outside frozen_paths, so a campaign could edit its own judge"
                );
                self.add(Some(ident), "judge-not-frozen", detail);
            }
        }
        let relative = self.relative(&given)?;
        if !relative.is_empty() && !under(&relative, &frozen) {
            let detail = text!(relative, " must be listed under frozen_paths");
            self.add(Some(&label), "project-not-frozen", detail);
        }
        let name = given.to_os().unwrap_or_default();
        let parent = parent_os(name.as_bytes());
        let policy = match parent.as_slice() {
            b"." => b"approval-policy.md".to_vec(),
            parent if parent.ends_with(b"/") => [parent, b"approval-policy.md"].concat(),
            parent => [parent, b"/approval-policy.md"].concat(),
        };
        let policy = self.relative(&Text::from_os(OsStr::from_bytes(&policy)))?;
        if !policy.is_empty() && !under(&policy, &frozen) {
            let detail = text!(policy, " must be listed under frozen_paths");
            self.add(Some(&label), "policy-not-frozen", detail);
        }
        Ok(source)
    }

    /// `relative` gives `path` resolved, relative to the resolved root, as POSIX text: `.` for the root
    /// itself, and the empty text without a root, for a path outside it and for a path or a root that
    /// no file name encodes or that holds a NUL.
    ///
    /// # Errors
    ///
    /// The refusals of [`resolved`], for `path` first and then for the root.
    pub fn relative(&self, path: &Text) -> Result<Text, Refusal> {
        if !self.args.root.as_ref().is_some_and(|root| !root.is_empty()) {
            return Ok(Text::new());
        }
        let (Some(root), Some(name)) = (self.root.as_ref(), path.to_os()) else {
            return Ok(Text::new());
        };
        let nul = |bytes: &[u8]| bytes.contains(&0);
        if nul(name.as_bytes()) || nul(root.as_os_str().as_bytes()) {
            return Ok(Text::new());
        }
        let found = resolved(Path::new(&name))?;
        let base = resolved(root)?;
        Ok(match found.strip_prefix(&base) {
            Ok(rest) if rest.as_os_str().is_empty() => Text::from("."),
            Ok(rest) => Text::from_os(rest.as_os_str()),
            Err(_) => Text::new(),
        })
    }
}

fn refused(class: &str, words: impl Into<Text>) -> Refusal {
    Refusal::failed(text!(class, ": ", words.into()))
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, Refusal> {
    match value {
        Value::Object(object) => object
            .get(key)
            .ok_or_else(|| refused("KeyError", Text::from(key).repr())),
        other => Err(refused(
            "TypeError",
            text!("'", type_name(other), "' object is not subscriptable"),
        )),
    }
}

fn items(value: &Value) -> Result<&[Value], Refusal> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(refused(
            "TypeError",
            text!(
                "the claim reads a list, and the value is of type ",
                type_name(other)
            ),
        )),
    }
}

fn hashable(value: &Value) -> Result<&Value, Refusal> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(refused(
            "TypeError",
            text!("unhashable type: '", type_name(value), "'"),
        )),
        other => Ok(other),
    }
}

/// `claim` renders `READINESS.md` from `doc`, the text of the project file and the summaries of the
/// status check, one line feed behind each line.
pub fn claim(project: &Text, doc: &Object, summaries: &[(Text, Text)]) -> Result<Text, Refusal> {
    let doc = Value::Object(doc.clone());
    let scenarios: Vec<&Value> = items(field(&doc, "scenarios")?)?.iter().collect();
    let empty = Value::Object(Object::new());
    let scenarios: Vec<&Value> = scenarios
        .into_iter()
        .map(|row| {
            if matches!(row, Value::Object(_)) {
                row
            } else {
                &empty
            }
        })
        .collect();
    let mut invariants: Vec<(&Value, &Value)> = Vec::new();
    for row in items(field(&doc, "invariants")?)? {
        let ident = hashable(field(row, "id")?)?;
        match invariants.iter_mut().find(|(name, _)| same(name, ident)) {
            Some(slot) => slot.1 = row,
            None => invariants.push((ident, row)),
        }
    }
    let count = |status: &str| -> Result<usize, Refusal> {
        let wanted = Value::String(Text::from(status));
        let mut found = 0;
        for row in &scenarios {
            found += usize::from(equal(field(row, "status")?, &wanted));
        }
        Ok(found)
    };
    let (open, held, broken, fixed) = (
        count("open")?,
        count("held")?,
        count("broken")?,
        count("fixed")?,
    );
    let mut lines: Vec<Text> = vec![
        text!("# Readiness claim: ", cell(field(&doc, "system")?)),
        Text::new(),
        Text::from(
            "Generated from `chaos/ledger.json`, `chaos/project.yaml` and the receipts. Edit those and render again.",
        ),
        Text::new(),
        text!(
            (held + fixed).to_string(),
            " of ",
            scenarios.len().to_string(),
            " scenarios held on the copy under test: ",
            held.to_string(),
            " held, ",
            fixed.to_string(),
            " held after a fix, ",
            broken.to_string(),
            " broken, ",
            open.to_string(),
            " open."
        ),
        Text::new(),
        Text::from("## Scenarios"),
        Text::new(),
        Text::from(
            "| Id | Scenario | Status | Live runs | Load | Fault | Invariants checked | Held runs required |",
        ),
        Text::from("| --- | --- | --- | --- | --- | --- | --- | --- |"),
    ];
    for row in &scenarios {
        let load = field(row, "load")?;
        let ident = field(row, "id")?;
        let mut shown = text!("`", str_of(ident), "`");
        if let Some(parent) = as_dict(row).get("parent") {
            shown = text!(shown, ", derived from `", str_of(parent), "`");
        }
        let summary = match hashable(ident)? {
            Value::String(ident) => summaries
                .iter()
                .find(|(name, _)| name == ident)
                .map(|(_, summary)| summary.clone()),
            _ => None,
        }
        .unwrap_or_else(|| Text::from("not compared with receipts"));
        let checked: Vec<Text> = items(field(row, "invariants")?)?
            .iter()
            .map(|name| text!("`", str_of(name), "`"))
            .collect();
        lines.push(text!(
            "| ",
            shown,
            " | ",
            cell(field(row, "text")?),
            " | ",
            str_of(field(row, "status")?),
            " | ",
            cell(&Value::String(summary)),
            " | ",
            str_of(field(load, "multiple")?),
            " times ",
            cell(field(load, "reference")?),
            " | ",
            cell(field(field(row, "fault")?, "kind")?),
            " | ",
            Text::join(", ", &checked),
            " | ",
            str_of(field(row, "runs_required")?),
            " |"
        ));
    }
    lines.extend([
        Text::new(),
        Text::from("## Invariants"),
        Text::new(),
        Text::from("| Id | Property | Kind | Agreed by | Threshold | Control |"),
        Text::from("| --- | --- | --- | --- | --- | --- |"),
    ]);
    for (_, row) in &invariants {
        let threshold: Vec<Text> = as_dict(get(as_dict(row), "threshold"))
            .iter()
            .filter(|(_, value)| number(value))
            .map(|(key, value)| text!(key, " ", str_of(value)))
            .collect();
        let threshold = match threshold.as_slice() {
            [] => Text::from("none"),
            shown => Text::join(", ", shown),
        };
        let property = field(row, "property")?;
        lines.push(text!(
            "| `",
            str_of(field(row, "id")?),
            "` | ",
            cell(field(property, "text")?),
            " | ",
            str_of(field(row, "kind")?),
            " | ",
            str_of(field(property, "agreed")?),
            " | ",
            cell(&Value::String(threshold)),
            " | ",
            str_of(field(field(row, "control")?, "kind")?),
            " |"
        ));
    }
    lines.extend([Text::new(), Text::from("## Fences"), Text::new()]);
    for row in items(field(&doc, "fences")?)? {
        lines.push(text!(
            "- `",
            str_of(field(row, "id")?),
            "`: ",
            cell(field(row, "text")?),
            " Enforced by: ",
            cell(field(row, "enforced_by")?)
        ));
    }
    lines.extend([
        Text::new(),
        Text::from("## What this claim does not show"),
        Text::new(),
    ]);
    for item in yaml_list(project, "differs_from_production", None) {
        let item = cell(&Value::String(item));
        lines.push(text!("- The copy differs from production: ", item));
    }
    for item in yaml_list(project, "out_of_scope", None) {
        let item = cell(&Value::String(item));
        lines.push(text!("- Out of scope by the owner's answer: ", item));
    }
    let (open, broken) = (
        Value::String(Text::from("open")),
        Value::String(Text::from("broken")),
    );
    for row in &scenarios {
        let status = field(row, "status")?;
        if equal(status, &open) || equal(status, &broken) {
            let ident = str_of(field(row, "id")?);
            let status = str_of(status);
            lines.push(text!(
                "- `",
                ident,
                "` is ",
                status,
                " and carries no hold."
            ));
        }
    }
    let seeded = Value::String(Text::from("seeded-evidence"));
    for (_, row) in &invariants {
        if equal(field(field(row, "control")?, "kind")?, &seeded) {
            lines.push(text!(
                "- The control for `",
                str_of(field(row, "id")?),
                "` is edited evidence. It shows the judge can report broken. \
                 It does not show that a run can reach the defect."
            ));
        }
    }
    for entry in as_list(get(as_dict(&doc), "excluded")) {
        lines.push(text!(
            "- ",
            cell(field(entry, "property")?),
            " (",
            str_of(field(entry, "reason")?),
            "): ",
            cell(field(entry, "detail")?)
        ));
    }
    lines.extend([Text::new(), Text::from("## Trusted base"), Text::new()]);
    for item in yaml_list(project, "trusted_base", None) {
        lines.push(text!("- ", cell(&Value::String(item))));
    }
    Ok(text!(Text::join("\n", &lines), "\n"))
}

#[cfg(test)]
#[path = "project_tests.rs"]
mod tests;
