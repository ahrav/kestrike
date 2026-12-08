use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::Path;

use super::anchor::{Across, anchor, resolved_under};
use super::next;
use super::registry::{self, ACTION, Model, Registry};
use crate::text::{Text, text};
use crate::tla_check::{Case, completes, definitions, identifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The refusals in order; an empty list is a pass.
    Refused(Vec<Text>),
    /// The one line that ends the check, in place of every refusal gathered before it.
    Ended(Text),
    /// The stop probe returned true.
    Stopped,
}

pub(super) enum End {
    Line(Text),
    Stopped,
}

/// `root` is absolute with every link resolved, holds no `..` part, and starts with one slash or
/// with three or more, which compare as one. `check` compares paths against `root` as given. If
/// `root` violates these requirements, `check` classifies every model and anchor as outside the
/// tree.
///
/// `check` treats an enrolled model or anchor file as outside the tree when path resolution stops
/// at a symlink cycle. A row's anchor passes when its tree-relative path is in normal form and
/// resolves to a regular file under `root`, its quote matches exactly once in that file, and its
/// digest, if present, equals the digest of the Rust item the quote opens.
///
/// A citation ending in `.rs` matches against comment-blanked text. A matching span counts when
/// its literal-masked view contains a non-whitespace character, including a preserved opener or
/// adjacent code. Every occurrence in other files' UTF-8 text counts after newline normalization.
/// Coverage combines cases with an expected exit status of zero.
/// A successful registry read reaches the first stop probe. Later probes run at model steps,
/// ahead of each uncached Rust read, and after a conflicting open during a write-lease wait.
#[must_use]
pub fn check(root: &Path, cases: &[Case], stop: &mut dyn FnMut() -> bool) -> Outcome {
    let registry = match registry::read(root) {
        Ok(registry) => registry,
        Err(line) => return Outcome::Ended(line),
    };
    if stop() {
        return Outcome::Stopped;
    }
    match judge(root, &registry, cases, stop) {
        Err(End::Stopped) => Outcome::Stopped,
        Err(End::Line(line)) => Outcome::Ended(line),
        Ok(refusals) => Outcome::Refused(refusals),
    }
}

fn judge(
    root: &Path,
    registry: &Registry,
    cases: &[Case],
    stop: &mut dyn FnMut() -> bool,
) -> Result<Vec<Text>, End> {
    let mut refusals = Vec::new();
    let mut known: BTreeMap<Text, BTreeSet<Text>> = BTreeMap::new();
    for model in &registry.models {
        let path = &model.path;
        let Some((name, file)) = inside(root, path) else {
            refusals.push(text!(
                path,
                ": an enrolled model must be named tla/<file> and lie in tla/ of the tree, where \
                 the TLC runner reads its models"
            ));
            continue;
        };
        // `inside` tested the resolved path, and this read opens the cited name under `root`. A
        // link that the walk cannot inspect, below a path of `PATH_MAX` bytes or more, can lead
        // this read out of the tree.
        let read = registry::utf8(&root.join(&file));
        let model_text = match read {
            Ok(read) => read,
            Err(reason) => return Err(End::Line(text!(path, " cannot be read: ", reason))),
        };
        let Some((body, defined)) = actions(stop, &model_text)? else {
            refusals.push(text!(path, ": the model defines no Next"));
            continue;
        };
        let Some(body) = next::unbound(&body) else {
            refusals.push(text!(
                path,
                ": a quantifier bound in Next reaches the end of Next without its ':'"
            ));
            continue;
        };
        let (defined, unnamed) = named(stop, &body, &defined)?;
        for piece in unnamed {
            refusals.push(text!(
                path,
                ": the disjunct ",
                piece.repr(),
                " of Next names no definition or takes a step of its own"
            ));
        }
        let covered = coverage(stop, &name, cases)?;
        for action in defined.difference(&covered) {
            refusals.push(text!(
                path,
                ": action ",
                action,
                " of Next is in no completing case's coverage in the TLC runner"
            ));
        }
        for action in covered.difference(&defined) {
            refusals.push(text!(
                path,
                ": coverage name ",
                action,
                " in the TLC runner is no action of Next"
            ));
        }
        known.insert(path.clone(), defined);
    }
    let mut seen: BTreeMap<(Text, Text, Text), usize> = BTreeMap::new();
    let mut across = Across::default();
    let enrolled: BTreeMap<&Text, &Model> = registry
        .models
        .iter()
        .map(|model| (&model.path, model))
        .collect();
    for row in &registry.rows {
        let label = text!(row.model, " ", row.kind, " ", row.name);
        let Some(model) = enrolled.get(&row.model) else {
            refusals.push(text!(label, ": the row's model is not enrolled"));
            continue;
        };
        if !model.kinds.contains(&row.kind) {
            refusals.push(text!(
                label,
                ": ",
                row.model,
                " does not enroll ",
                row.kind,
                " rows"
            ));
            continue;
        }
        if let Some(actions) = known.get(&row.model)
            && !actions.contains(&row.name)
        {
            refusals.push(text!(
                label,
                ": the row names no ",
                row.kind,
                " of ",
                row.model
            ));
        }
        let key = (row.model.clone(), row.kind.clone(), row.name.clone());
        let count = seen.entry(key).or_default();
        *count += 1;
        if *count == 2 {
            refusals.push(text!(label, ": two rows name this ", row.kind));
        }
        if row.anchors.is_some() == row.abstraction {
            let held = if row.abstraction { "both" } else { "neither" };
            refusals.push(text!(
                label,
                ": the row holds ",
                held,
                " of an anchor and an abstraction text"
            ));
        }
        for (number, held) in row.anchors.iter().flatten().enumerate() {
            let label = text!(label, " anchor ", number);
            refusals.extend(anchor(stop, &mut across, root, &label, held)?);
        }
    }
    for (model, actions) in &known {
        for action in actions {
            let key = (model.clone(), Text::from(ACTION), action.clone());
            if !seen.contains_key(&key) {
                refusals.push(text!(model, " action ", action, ": the action has no row"));
            }
        }
    }
    Ok(refusals)
}

fn inside(root: &Path, path: &Text) -> Option<(Text, OsString)> {
    let (head, name) = path.rpartition(b'/');
    if head != "tla" || name.is_empty() || name == "." {
        return None;
    }
    resolved_under(root, path)?;
    Some((name, path.to_os()?))
}

type NextBody = (Vec<u32>, BTreeSet<Text>);

fn actions(stop: &mut dyn FnMut() -> bool, module: &str) -> Result<Option<NextBody>, End> {
    if stop() {
        return Err(End::Stopped);
    }
    let parsed = definitions(module).map_err(|error| {
        End::Line(text!(
            "the TLC runner refuses the model: ",
            error.to_string()
        ))
    })?;
    Ok(parsed.get("Next").map(|body| {
        let defined = parsed
            .ordered()
            .iter()
            .filter(|d| d.name != "Next")
            .map(|d| Text::from(d.name.as_str()))
            .collect();
        (
            next::unquoted(&next::points(&Text::from(body.body.as_str()))),
            defined,
        )
    }))
}

fn named(
    stop: &mut dyn FnMut() -> bool,
    body: &[u32],
    defined: &BTreeSet<Text>,
) -> Result<(BTreeSet<Text>, Vec<Text>), End> {
    if stop() {
        return Err(End::Stopped);
    }
    let known = |name: &str| defined.contains(&Text::from(name));
    let unnamed = next::disjuncts(body)
        .into_iter()
        .filter(|piece| next::structured(piece))
        .filter(|piece| {
            next::steps(piece)
                || !identifiers(next::text_of(piece).to_str().expect("a Unicode model")).any(known)
        })
        .map(next::collapsed)
        .collect();
    let body = next::text_of(body);
    let named = identifiers(body.to_str().expect("a Unicode model"))
        .filter(|name| known(name))
        .map(Text::from)
        .collect();
    Ok((named, unnamed))
}

fn coverage(
    stop: &mut dyn FnMut() -> bool,
    name: &Text,
    cases: &[Case],
) -> Result<BTreeSet<Text>, End> {
    if stop() {
        return Err(End::Stopped);
    }
    let mut covered = BTreeSet::new();
    for case in cases.iter().filter(|case| *name == case.target.as_str()) {
        let completes = completes(case).map_err(|error| {
            End::Line(text!(
                "the TLC runner cannot list its cases: ",
                error.to_string()
            ))
        })?;
        if completes {
            covered.extend(
                case.coverage
                    .iter()
                    .map(|action| Text::from(action.as_str())),
            );
        }
    }
    Ok(covered)
}
