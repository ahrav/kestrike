use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Component, Path};

use super::anchor::{Across, anchor};
use super::next;
use super::registry::End;
use super::registry::lease::{live, settled};
use super::registry::{self, ACTION, Model, Registry, Row};
use crate::json::{Object, Value};
use crate::quint_check::{Case as QuintCase, DISPATCH, Refusal, forms, model_actions};
use crate::text::{Text, text};
use crate::tla_check::{Case, Definitions, completes, definitions, identifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The refusals in order; an empty list is a pass.
    Refused(Vec<Text>),
    /// The one line that ends the check, in place of every refusal gathered before it. A refusal
    /// and this line hold a row's label, a cited path, a resolved path and the path of an unread
    /// model as written, a carriage return or a line feed included, so a caller that prints lines
    /// escapes them. The two lines on a model the runner refuses and on a case with an unknown
    /// outcome quote the model path, and the second the case name, as [`Text::repr`] writes them.
    Ended(Text),
    /// `stop` returned `true` after the registry's read, before a library step, before the definition of an
    /// action is read, before reading a cited Rust file, or during a write-lease wait on the registry, a
    /// model or a cited file.
    Stopped,
}

/// `root` is absolute with every link resolved, holds no `..` part, and starts with one slash or
/// with three or more, which compare as one. `check` compares paths against `root` as given. If
/// `root` violates these requirements, `check` classifies every model and anchor as outside the
/// tree.
///
/// `check` treats an enrolled model or anchor file as outside the tree when path resolution stops
/// at a symlink cycle. An anchor on a code site passes when its tree-relative path is in normal form
/// and resolves to a regular file under `root`, its quote matches exactly once in that file, and its
/// digest, if present, equals the digest of the Rust item the quote opens. For `.rs` files, `check`
/// counts a match when its span contains a non-whitespace character in the masked text:
/// [`crate::rust_text::code_text`] blanks each comment, and [`crate::rust_text::masked_literals`]
/// blanks each string and character literal behind its opening quote, and each raw literal behind
/// its `r`; a `b` or `c` prefix stays. In every other file, `check` counts each occurrence of the
/// quote.
///
/// An anchor of a row of a TLA+ model on that model itself is the action's own and names no code site, so
/// none of those rules holds for it. It quotes the name of the row, which can stand in the model at any
/// number of places, and records the digest of [`Definitions::reading`], the text of the action's definition
/// and of each one of the same module that it reaches. `check` refuses another quote on any row, and for a
/// row of an action each digest that differs from the current one and a row that records none.
///
/// `check` combines coverage from unmodified cases whose expected exit status is zero.
#[must_use]
pub fn check(root: &Path, cases: &[Case], stop: &mut dyn FnMut() -> bool) -> Outcome {
    let registry = match registry::read(root, stop) {
        Ok(registry) => registry,
        Err(End::Stopped) => return Outcome::Stopped,
        Err(End::Line(line)) => return Outcome::Ended(line),
    };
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
    live(stop)?;
    let root_valid = crate::paths::root(root.as_os_str().as_encoded_bytes()) == "/"
        && !root.components().any(|part| part == Component::ParentDir)
        && root.canonicalize().map_err(|error| {
            End::Line(text!("the root cannot be resolved: ", error.to_string()))
        })? == root;
    let mut refusals = Vec::new();
    let mut known: BTreeMap<Text, BTreeSet<Text>> = BTreeMap::new();
    let mut digests: BTreeMap<(Text, Text), String> = BTreeMap::new();
    for model in &registry.models {
        let path = &model.path;
        let Some((name, file)) = root_valid.then(|| inside(path)).flatten() else {
            refusals.push(outside(path));
            continue;
        };
        let Some(model_text) = model_text(root, &file, path, stop)? else {
            refusals.push(outside(path));
            continue;
        };
        live(stop)?;
        if let Some(family) = family(path) {
            let (picked, taken) = quint_actions(path, family, &model_text, stop)?;
            for action in picked.difference(&taken) {
                refusals.push(text!(
                    path,
                    ": action ",
                    action,
                    " of step is in no reached recipe of the Quint runner"
                ));
            }
            for action in taken.difference(&picked) {
                refusals.push(text!(
                    path,
                    ": recipe name ",
                    action,
                    " in the Quint runner is no action of step"
                ));
            }
            known.insert(path.clone(), picked);
            continue;
        }
        let found = model_definitions(path, &model_text)?;
        let Some((body, defined)) = actions(&found) else {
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
        live(stop)?;
        let (defined, unnamed) = named(&body, &defined);
        for piece in unnamed {
            refusals.push(text!(
                path,
                ": the disjunct ",
                piece.repr(),
                " of Next names no definition or takes a step of its own"
            ));
        }
        live(stop)?;
        let covered = coverage(path, &name, cases)?;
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
        for action in &defined {
            live(stop)?;
            let reading = action.to_str().and_then(|name| found.reading(name));
            let reading = reading.expect("an action of Next names a definition of its model");
            let digest = crate::python::hexdigest(reading.as_bytes());
            digests.insert((path.clone(), action.clone()), digest);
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
        let (own, sites): (Vec<_>, Vec<_>) = (row.anchors.iter().flatten().enumerate())
            .partition(|(_, held)| on_its_model(row, held));
        if sites.is_empty() != row.abstraction {
            let held = if row.abstraction { "both" } else { "neither" };
            refusals.push(text!(
                label,
                ": the row holds ",
                held,
                " of an anchor and an abstraction text"
            ));
        }
        let current = digests.get(&(row.model.clone(), row.name.clone()));
        refusals.extend(recorded(&label, row, current, &own));
        for (number, held) in sites {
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

/// Whether `held`, an anchor of `row`, is the action's own: an anchor on the TLA+ model of the row.
fn on_its_model(row: &Row, held: &Object) -> bool {
    family(&row.model).is_none()
        && matches!(held.get("path"), Some(Value::String(path)) if *path == row.model)
}

/// The refusals of `own`, the anchors of `row` on its own model. `current` is the digest of the text of the
/// action's definition and of each one of the same module that it reaches, and `None` for a row that names
/// no action of a TLA+ model that the check read.
fn recorded(
    label: &Text,
    row: &Row,
    current: Option<&String>,
    own: &[(usize, &Object)],
) -> Vec<Text> {
    let mut refusals = Vec::new();
    let mut digests = 0_usize;
    for (number, held) in own {
        let label = text!(label, " anchor ", *number);
        if let Some(Value::String(quote)) = held.get("quote")
            && *quote != row.name
        {
            refusals.push(text!(
                label,
                ": the quote ",
                quote.repr(),
                " on the row's own model is not the name of its action"
            ));
        }
        if let Some(Value::String(digest)) = held.get("digest") {
            digests += 1;
            if let Some(current) = current
                && *digest != current.as_str()
            {
                refusals.push(text!(
                    label,
                    ": the definition of ",
                    row.name,
                    " or one that it reaches in ",
                    row.model,
                    " changed; read its old text beside the new one and the row, then record its current \
                     digest ",
                    current
                ));
            }
        }
    }
    if let Some(current) = current
        && digests == 0
    {
        refusals.push(text!(
            label,
            ": no anchor on ",
            row.model,
            " records the digest of the action's definition; read the definition, each one that it \
             reaches there and the row, then record its current digest ",
            current
        ));
    }
    refusals
}

fn outside(path: &Text) -> Text {
    text!(
        path,
        ": an enrolled model must be named tla/<file> or quint/<family>.qnt and lie in that directory of \
         the tree, where its runner reads its models"
    )
}

fn unread_model(path: &Text, reason: &str) -> End {
    End::Line(text!(path, " cannot be read: ", reason))
}

fn model_text(
    root: &Path,
    file: &std::ffi::OsStr,
    cited: &Text,
    stop: &mut dyn FnMut() -> bool,
) -> Result<Option<String>, End> {
    let file = match settled(stop, crate::process::POLL, || {
        registry::open_model(root, Path::new(file))
    })? {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(None),
        Err(error) => return Err(unread_model(cited, &error.to_string())),
    };
    let bytes =
        registry::model_bytes(file).map_err(|error| unread_model(cited, &error.to_string()))?;
    registry::decoded(bytes)
        .map(Some)
        .map_err(|error| unread_model(cited, &error))
}

fn inside(path: &Text) -> Option<(Text, OsString)> {
    let (head, name) = path.rpartition(b'/');
    if (head != "tla" && family(path).is_none()) || name.is_empty() || name == "." {
        return None;
    }
    let file = path.to_os()?;
    (!file.as_encoded_bytes().contains(&0)).then_some((name, file))
}

fn family(path: &Text) -> Option<&str> {
    let family = (path.to_str()?.strip_prefix("quint/")?).strip_suffix(".qnt")?;
    (!family.is_empty() && !family.contains(['/', '\0'])).then_some(family)
}

fn quint_actions(
    path: &Text,
    family: &str,
    model: &str,
    stop: &mut dyn FnMut() -> bool,
) -> Result<(BTreeSet<Text>, BTreeSet<Text>), End> {
    let refused = |refusal: Refusal| {
        End::Line(text!(
            path.repr(),
            ": the Quint runner refuses the model: ",
            refusal.to_string()
        ))
    };
    let picked = model_actions(model, Path::new(family)).map_err(refused)?;
    let picked = picked.iter().filter(|action| *action != "init");
    live(stop)?;
    let own = forms::typecheck(family).map_err(refused)?;
    let cases = DISPATCH.family_cases(&own, Some(model)).map_err(refused)?;
    let reached = cases.iter().map(QuintCase::fields).filter(|case| {
        case.mutations.is_empty() && case.trace.is_some() && !case.recipe.is_empty()
    });
    let taken = reached.flat_map(|case| &case.recipe).map(|entry| {
        let action = entry.split('(').next().unwrap_or(entry);
        Text::from(action)
    });
    Ok((
        picked.map(|action| Text::from(action.as_str())).collect(),
        taken.collect(),
    ))
}

fn model_definitions(path: &Text, module: &str) -> Result<Definitions, End> {
    definitions(module).map_err(|error| {
        End::Line(text!(
            path.repr(),
            ": the TLC runner refuses the model: ",
            error.to_string()
        ))
    })
}

type NextBody = (Vec<u32>, BTreeSet<Text>);

fn actions(parsed: &Definitions) -> Option<NextBody> {
    parsed.get("Next").map(|body| {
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
    })
}

fn named(body: &[u32], defined: &BTreeSet<Text>) -> (BTreeSet<Text>, Vec<Text>) {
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
    (named, unnamed)
}

fn coverage(path: &Text, name: &Text, cases: &[Case]) -> Result<BTreeSet<Text>, End> {
    let mut covered = BTreeSet::new();
    for case in cases.iter().filter(|case| *name == case.target.as_str()) {
        let completes = completes(case).map_err(|error| {
            End::Line(text!(
                path.repr(),
                ": TLC runner case ",
                Text::from(case.name.as_str()).repr(),
                ": ",
                error.to_string()
            ))
        })?;
        if completes && case.mutation.is_none() {
            covered.extend(
                case.coverage
                    .iter()
                    .map(|action| Text::from(action.as_str())),
            );
        }
    }
    Ok(covered)
}
