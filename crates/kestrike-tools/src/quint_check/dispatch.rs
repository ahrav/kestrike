//! Family lookup follows name order. Case generation follows module order and trusts the caller's source directory.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use super::case::property_repr;
use super::{Case, Command, Refusal, Settings, forms};
use crate::text::newlines;

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;

pub(super) const ORDER: &[&[&str]] = &[
    &["session"],
    &["detect", "route"],
    &["tenure"],
    &["prefix"],
    &["coverage"],
    &["capture"],
    &["preserve"],
    &["suffix"],
    &["fill"],
    &["watchdog"],
    &["put"],
    &["identity"],
    &["board"],
    &["read"],
    &["burst"],
    &["escrow"],
    &["mempool"],
    &["custody"],
    &["settle"],
    &["episode"],
    &["claims"],
    &["pool"],
    &["gate"],
    &["grace"],
    &["window"],
    &["visit"],
    &["reclaim"],
    &["extent"],
    &["watermark"],
    &["loss"],
    &["lookup"],
    &["allowance"],
    &["report"],
    &["creation"],
    &["standbys"],
    &["parked"],
    &["register"],
    &["marklog"],
    &["mint"],
    &["saturation"],
    &["keyops"],
    &["join"],
    &["binder"],
    &["overlap"],
];

pub(super) fn family_names() -> impl Iterator<Item = &'static str> {
    ORDER.iter().flat_map(|group| group.iter().copied())
}

/// Input filenames and contents in write order.
pub type InputTexts = Vec<(String, String)>;
type Argv = fn(&Case, &OsStr, &Path, Option<u16>, Option<&str>) -> Result<Vec<OsString>, Refusal>;

/// Co-registered members of a group share one static module and its interleaved generator.
pub(super) struct Module {
    pub(super) witness_model: Option<&'static str>,
    pub(super) cases: fn(Option<&str>) -> Result<Vec<Case>, Refusal>,
}

pub struct Family {
    pub(super) constants: &'static [(&'static str, &'static str)],
    pub(super) module: &'static Module,
    pub(super) inputs: fn(&Case, &Path) -> Result<InputTexts, Refusal>,
    pub(super) argv: Argv,
    pub(super) binds_traces: bool,
}

/// Registration names must be unique and strictly ascending for binary lookup.
pub struct Dispatch(pub(super) &'static [(&'static str, &'static Family)]);

pub const DISPATCH: Dispatch = Dispatch(&[
    ("coverage", &super::coverage::FAMILY),
    ("join", &super::join::FAMILY),
    ("prefix", &super::prefix::FAMILY),
    ("preserve", &super::preserve::FAMILY),
]);

impl Dispatch {
    fn registered(&self, name: &str) -> Option<&Family> {
        self.0
            .binary_search_by_key(&name, |(key, _)| key)
            .ok()
            .map(|i| self.0[i].1)
    }

    pub fn family_checks(&self, case: &Case) -> Result<&Family, Refusal> {
        let f = case.fields();
        self.registered(&f.family).ok_or_else(|| {
            let reason = if family_names().any(|name| name == f.family) {
                format!("family {} is not registered", f.family)
            } else {
                format!("unknown family {}", f.family)
            };
            Refusal(format!("{}: {reason}", f.name))
        })
    }

    pub fn constants(&self, case: &Case) -> Result<Settings, Refusal> {
        let mut result = Settings::default();
        for &(k, v) in self.family_checks(case)?.constants {
            result.insert(k.into(), v.into());
        }
        for (k, v) in case.fields().settings.entries() {
            result.insert(k.clone(), v.clone());
        }
        Ok(result)
    }

    /// Unknown settings take precedence over inapplicable settings, then trace binding, then file reads.
    pub fn inputs(&self, case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
        let family = self.family_checks(case)?;
        let f = case.fields();
        let settings = f.settings.entries();
        let mut unknown: Vec<_> = settings
            .iter()
            .map(|(k, _)| k)
            .filter(|k| !family.constants.iter().any(|(key, _)| key == k))
            .collect();
        if !unknown.is_empty() {
            unknown.sort_unstable();
            let names = unknown
                .into_iter()
                .map(|k| property_repr(k))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Refusal(format!(
                "{}: settings [{names}] name no {} constant",
                f.name, f.family
            )));
        }
        if !settings.is_empty() && matches!(f.command, Command::Typecheck | Command::Replay) {
            let kind = if f.command == Command::Replay {
                "replay"
            } else {
                "typecheck"
            };
            return Err(Refusal(format!("{}: a {kind} applies no settings", f.name)));
        }
        if f.command == Command::Replay && family.binds_traces {
            return Err(Refusal(format!(
                "{}: the {} replay requires committed traces",
                f.name, f.family
            )));
        }
        (family.inputs)(case, source)
    }

    /// The caller supplies the normalized witness text used for generation. For TLC the first
    /// `--step` value determines whether the command selects the declared scheduler.
    pub fn command(
        &self,
        case: &Case,
        quint: &OsStr,
        directory: &Path,
        port: Option<u16>,
        model: Option<&str>,
    ) -> Result<Vec<OsString>, Refusal> {
        let argv = (self.family_checks(case)?.argv)(case, quint, directory, port, model)?;
        checked_argv(case, argv)
    }

    /// The caller supplies the normalized witness text, or `None` for a model-free generator.
    pub fn family_cases(&self, case: &Case, model: Option<&str>) -> Result<Vec<Case>, Refusal> {
        let family = self.family_checks(case)?;
        let name = &case.fields().family;
        Ok(module_cases(name, family, model)?
            .into_iter()
            .filter(|c| &c.fields().family == name)
            .collect())
    }

    /// Every witness model must read as UTF-8 before the first generator runs.
    pub fn cases(&self, source: &Path) -> Result<Vec<Case>, Refusal> {
        self.cases_closing(source, crate::fixtures::close)
    }

    fn cases_closing(
        &self,
        source: &Path,
        mut close: impl FnMut(File) -> io::Result<()>,
    ) -> Result<Vec<Case>, Refusal> {
        let mut loaded = Vec::new();
        for &group in ORDER {
            if let Some((name, family)) = group
                .iter()
                .find_map(|&name| Some((name, self.registered(name)?)))
            {
                let model = family
                    .module
                    .witness_model
                    .map(|file| {
                        let path = source.join(file);
                        let failed = |e| Refusal(format!("{}: {e}", path.display()));
                        let mut file = File::open(&path).map_err(failed)?;
                        let mut text = String::new();
                        let read = file.read_to_string(&mut text);
                        close(file).map_err(failed)?;
                        read.map(|_| newlines(text)).map_err(failed)
                    })
                    .transpose()?;
                loaded.push((name, family, model));
            }
        }
        let mut cases = Vec::new();
        for (name, family, model) in loaded {
            for case in module_cases(name, family, model.as_deref())? {
                if self.registered(&case.fields().family).is_some() {
                    cases.push(case);
                }
            }
        }
        Ok(cases)
    }
}

fn module_cases(name: &str, family: &Family, model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = Vec::new();
    if name == "join" {
        cases.push(forms::typecheck(name)?);
    }
    cases.extend((family.module.cases)(model)?);
    Ok(cases)
}

fn checked_argv(case: &Case, argv: Vec<OsString>) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Tlc {
        let step = argv
            .windows(2)
            .find(|pair| pair[0] == "--step")
            .map(|pair| pair[1].as_os_str());
        if let Some(wanted) = f.step.as_deref().filter(|s| !s.is_empty())
            && step != Some(OsStr::new(wanted))
        {
            return Err(Refusal(format!(
                "{}: the {} command drops the case's step {wanted}",
                f.name, f.family
            )));
        }
        if !f.recipe.is_empty() && step != Some(OsStr::new("recipe")) {
            return Err(Refusal(format!(
                "{}: the {} command drops the case's recipe",
                f.name, f.family
            )));
        }
    }
    Ok(argv)
}
