//! [`Regressions`] says why a test id names no `#[test]` function of a regression file. The
//! conditions of a test are the `cfg` attributes on one way to it: those that open each scope
//! from the crate root onward, those on each `mod` item along the path, and those on the test
//! function. `Regressions` weighs them together with the option `test`. `Regressions` checks
//! paths from each target root.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::fault::Fault;
use super::lane::weighed;
use super::module_walk::{ModuleWalk, cfg_met};
use super::rows::Target;
use crate::classes::{WORD, compiled};
use crate::json::{Text, Value};
use crate::python;
use crate::text::{text, words};

/// The shape of a test id: names joined by `::`, each an ASCII letter or `_` and then word
/// characters. The pattern leaves a name's length open, so its program stays small, and
/// [`is_test_id`] holds each name to [`NAME_LIMIT`].
static TEST_ID: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A[A-Za-z_]{WORD}*(?:::[A-Za-z_]{WORD}*)*\z")));

/// The most characters a name of a test id holds.
const NAME_LIMIT: usize = 200;

/// Whether `id` is a test id: the shape of [`TEST_ID`] with at most [`NAME_LIMIT`] characters
/// in each name. No name of that shape holds a `:`, so each `::` of `id` separates two names.
pub(super) fn is_test_id(id: &str) -> bool {
    TEST_ID.is_match(id)
        && id
            .split("::")
            .all(|name| name.chars().count() <= NAME_LIMIT)
}

const UNWEIGHED: &str = "stands under conditions that cannot be weighed: ";

/// `Regressions` keeps one [`ModuleWalk`] for each crate directory, so the rows of one crate
/// share its reads.
pub struct Regressions {
    top: PathBuf,
    walks: HashMap<PathBuf, ModuleWalk>,
}

impl Regressions {
    /// `Regressions` displays file paths relative to the checkout root `top`.
    pub fn new(top: &Path) -> Self {
        Self {
            top: top.to_owned(),
            walks: HashMap::new(),
        }
    }

    /// `regression_gap` returns `None` when `test` names a `#[test]` function of the file of
    /// `target` that some build compiles, unless an unparseable predicate takes precedence. A
    /// diagnostic gives the reason for refusal: an invalid test ID, a test predicate the formula
    /// reader cannot parse, a test for which every path has conditions that are jointly
    /// unsatisfiable or unweighable, a module path with no matching `#[test]` function in the
    /// target file, or an unreadable source file. An unparseable predicate takes precedence
    /// even when another path satisfies its conditions and even when the predicate appears on a
    /// test declaration under `#[cfg(any())]` or `#[cfg(false)]`.
    ///
    /// # Errors
    ///
    /// `regression_gap` returns the walk's `RecursionError` fault for an id of more names than
    /// the walk follows, and a `ValueError` fault for a target file outside the checkout.
    pub fn regression_gap(&mut self, target: &Target, test: &Value) -> Result<Option<Text>, Fault> {
        let shown = python::repr_3_9(test);
        let id = match test {
            Value::String(id) => id.to_str().filter(|id| is_test_id(id)),
            _ => None,
        };
        let Some(id) = id else {
            return Ok(Some(text!("fix.regression test ", shown, " is no test ID")));
        };
        let (path, leaf) = id.rsplit_once("::").unwrap_or(("", id));
        let names: Vec<&str> = path.split("::").filter(|_| !path.is_empty()).collect();
        let walk = self
            .walks
            .entry(target.crate_dir.clone())
            .or_insert_with(|| ModuleWalk::new(&target.crate_dir));
        let ways = match conditions(walk, target, &names, leaf) {
            Err(fault) if fault.class() == "Unreadable" => {
                let reason = fault.reason();
                return Ok(Some(text!(
                    "fix.regression test ",
                    shown,
                    " cannot be resolved: ",
                    reason
                )));
            }
            ways => ways?,
        };
        let refused = match ways {
            Weighed {
                torn: Some(torn), ..
            } => Some(torn),
            Weighed {
                met: false,
                unmet: Some(unmet),
                ..
            } => Some(unmet),
            Weighed { met: true, .. } => return Ok(None),
            _ => None,
        };
        if let Some(reason) = refused {
            return Ok(Some(text!("fix.regression test ", shown, " ", reason)));
        }
        let top = self
            .top
            .canonicalize()
            .map_err(|error| Fault::system(&self.top, &error))?;
        let relative = target.file.strip_prefix(&top).map_err(|_| {
            Fault::new(
                "ValueError",
                text!(target.file, " is not in the subpath of ", top),
            )
        })?;
        let file = python::repr_3_9(&Value::String(Text::from_os(relative.as_os_str())));
        Ok(Some(text!(
            "fix.regression ",
            file,
            " declares no #[test] fn ",
            shown
        )))
    }
}

/// `met` records whether any way satisfies the test configuration. `unmet` retains the first
/// diagnostic for a way the configuration fails to satisfy or the reader fails to evaluate.
/// `torn` retains the first `Unparsed` fault's reason prefixed with `UNWEIGHED`.
struct Weighed {
    met: bool,
    unmet: Option<Text>,
    torn: Option<Text>,
}

fn conditions(
    walk: &ModuleWalk,
    target: &Target,
    names: &[&str],
    leaf: &str,
) -> Result<Weighed, Fault> {
    let mut ways = Weighed {
        met: false,
        unmet: None,
        torn: None,
    };
    let unweighed = |fault: &Fault| text!(UNWEIGHED, fault.reason());
    for root in &target.roots {
        for way in walk.module_walks(root, names, true)? {
            if way.file() != target.file {
                continue;
            }
            for predicate in walk.scope_tests(&way, leaf, true)?.iter().flatten() {
                if let Err(fault) = weighed(predicate)
                    && fault.class() == "Unparsed"
                {
                    ways.torn.get_or_insert_with(|| unweighed(&fault));
                }
            }
            for own in walk.scope_tests(&way, leaf, false)? {
                let all: Vec<String> = way.conditions().iter().cloned().chain(own).collect();
                match cfg_met(&all, &[("test", None)]) {
                    Ok(true) => ways.met = true,
                    Ok(false) => {
                        ways.unmet.get_or_insert_with(|| {
                            let joined = |predicate: &String| {
                                format!("cfg({})", words(predicate).collect::<Vec<_>>().join(" "))
                            };
                            let listed: Vec<String> = all.iter().map(joined).collect();
                            text!(
                                "stands under conditions that no build meets together: ",
                                listed.join(", ")
                            )
                        });
                    }
                    Err(fault) if fault.class() == "Unparsed" => {
                        ways.torn.get_or_insert_with(|| unweighed(&fault));
                    }
                    Err(fault) => {
                        ways.unmet.get_or_insert_with(|| unweighed(&fault));
                    }
                }
            }
        }
    }
    Ok(ways)
}
