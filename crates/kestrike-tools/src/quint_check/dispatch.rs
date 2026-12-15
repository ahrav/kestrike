//! Family lookup follows name order. Case generation follows module order and trusts the caller's source directory.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use super::case::property_repr;
use super::traces::{Traces, verify_fixtures};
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

pub(super) const DETECT_WITNESS_REPLAY: &str = "detect-witness-replay";

/// Co-registered members of a group share one static module and its interleaved generator.
pub(super) struct Module {
    /// Source-relative UTF-8 model; the generator receives its text with normalized line endings.
    pub(super) witness_model: Option<&'static str>,
    /// The join generator supplies projections; dispatch prepends the join typecheck.
    pub(super) cases: fn(Option<&str>) -> Result<Vec<Case>, Refusal>,
}

/// A case's owner supplies its input texts and argv, even when another module generated the case.
pub struct Family {
    pub(super) constants: &'static [(&'static str, &'static str)],
    pub(super) module: &'static Module,
    pub(super) inputs: fn(&Case, &Path) -> Result<InputTexts, Refusal>,
    pub(super) argv: Argv,
    pub(super) binds_traces: Traces,
}

/// Registration names must be unique and strictly ascending for binary lookup.
pub struct Dispatch(pub(super) &'static [(&'static str, &'static Family)]);

pub const DISPATCH: Dispatch = Dispatch(&[
    ("allowance", &super::allowance::FAMILY),
    ("binder", &super::binder::FAMILY),
    ("board", &super::board::FAMILY),
    ("burst", &super::burst::FAMILY),
    ("capture", &super::capture::FAMILY),
    ("claims", &super::claims::FAMILY),
    ("coverage", &super::coverage::FAMILY),
    ("creation", &super::creation::FAMILY),
    ("custody", &super::custody::FAMILY),
    ("detect", &super::detect_route::FAMILY),
    ("episode", &super::episode::FAMILY),
    ("escrow", &super::escrow::FAMILY),
    ("extent", &super::extent::FAMILY),
    ("fill", &super::fill::FAMILY),
    ("gate", &super::gate::FAMILY),
    ("grace", &super::grace::FAMILY),
    ("identity", &super::identity::FAMILY),
    ("join", &super::join::FAMILY),
    ("keyops", &super::keyops::FAMILY),
    ("lookup", &super::lookup::FAMILY),
    ("loss", &super::loss::LOSS),
    ("marklog", &super::marklog::FAMILY),
    ("mempool", &super::mempool::FAMILY),
    ("mint", &super::mint::FAMILY),
    ("overlap", &super::overlap::FAMILY),
    ("parked", &super::parked::FAMILY),
    ("pool", &super::pool::FAMILY),
    ("prefix", &super::prefix::FAMILY),
    ("preserve", &super::preserve::FAMILY),
    ("put", &super::put::FAMILY),
    ("read", &super::read::READ),
    ("reclaim", &super::reclaim::FAMILY),
    ("register", &super::register::FAMILY),
    ("report", &super::report::FAMILY),
    ("route", &super::detect_route::FAMILY),
    ("saturation", &super::saturation::FAMILY),
    ("session", &super::session::FAMILY),
    ("settle", &super::settle::FAMILY),
    ("standbys", &super::standbys::FAMILY),
    ("suffix", &super::suffix::SUFFIX),
    ("tenure", &super::tenure::FAMILY),
    ("visit", &super::visit::FAMILY),
    ("watchdog", &super::watchdog::FAMILY),
    ("watermark", &super::watermark::FAMILY),
    ("window", &super::window::FAMILY),
]);

/// Ordered cases and the normalized witness texts from their load.
pub struct LoadedCases<'d> {
    dispatch: &'d Dispatch,
    cases: Vec<Case>,
    models: Vec<(&'static [&'static str], String)>,
}

impl LoadedCases<'_> {
    pub fn cases(&self) -> &[Case] {
        &self.cases
    }

    #[cfg(target_os = "linux")]
    pub(super) fn dispatch(&self) -> &Dispatch {
        self.dispatch
    }

    /// `model` returns the normalized witness text this load read for the group that holds `family`, or
    /// `None` where no registered group holds `family` or its group names no witness model.
    pub fn model(&self, family: &str) -> Option<&str> {
        self.models
            .iter()
            .find(|(group, _)| group.contains(&family))
            .map(|(_, text)| text.as_str())
    }

    /// Uses the case owner's witness text from this load, even if the source has since changed.
    pub fn command(
        &self,
        case: &Case,
        quint: &OsStr,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<OsString>, Refusal> {
        self.dispatch.command(
            case,
            quint,
            directory,
            port,
            self.model(&case.fields().family),
        )
    }
}

impl Dispatch {
    pub(super) fn registered(&self, name: &str) -> Option<&Family> {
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
        let constants = self.family_checks(case)?.constants;
        Ok(Settings::overlaid(constants, &case.fields().settings))
    }

    /// Unknown settings take precedence over inapplicable settings, then trace binding, then file reads.
    /// When `replay_traces` returns `Ok(Some(declared))`, `inputs` verifies `declared.directory()`, joined
    /// to `top` and normalized by `paths::pure_bytes`, against the models under `source` before the
    /// family reads its input texts.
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
            let kind = f.command.name();
            return Err(Refusal(format!("{}: a {kind} applies no settings", f.name)));
        }
        if let Some(declared) = self.replay_traces(case)? {
            let top = OsString::from_vec(crate::paths::parent_os(source.as_os_str().as_bytes()));
            verify_fixtures(
                &super::forms::pure_joined(Path::new(&top), declared.directory()),
                source,
                declared.key(),
                declared.traces(),
            )?;
        }
        (family.inputs)(case, source)
    }

    /// Pass the normalized witness text used for generation. TLC step and recipe checks compare
    /// only the argument following the first `--step`.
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

    /// Lists the named family's cases from its own module using caller-supplied normalized text,
    /// or `None` for a model-free generator. The bulk listing also includes cases from other modules.
    pub fn family_cases(&self, case: &Case, model: Option<&str>) -> Result<Vec<Case>, Refusal> {
        let family = self.family_checks(case)?;
        let name = &case.fields().family;
        Ok(module_cases(name, family, model)?
            .into_iter()
            .filter(|c| &c.fields().family == name)
            .collect())
    }

    /// List-only entry. Use [`Self::load_cases`] to build commands with the same witness texts.
    /// Undeclared owners remain visible for selection and are refused on family lookup.
    pub fn cases(&self, source: &Path) -> Result<Vec<Case>, Refusal> {
        Ok(self.load_cases(source)?.cases)
    }

    /// All witness reads and closes precede generation. Keep the listing to build commands from those texts.
    pub fn load_cases(&self, source: &Path) -> Result<LoadedCases<'_>, Refusal> {
        self.load_closing(source, crate::fixtures::close)
    }

    fn load_closing(
        &self,
        source: &Path,
        mut close: impl FnMut(File) -> io::Result<()>,
    ) -> Result<LoadedCases<'_>, Refusal> {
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
                        let path = super::forms::pure_joined(source, file);
                        let failed = |e| Refusal(format!("{}: {e}", path.display()));
                        read_model_closing(&path, &mut close).map_err(failed)
                    })
                    .transpose()?;
                loaded.push((group, name, family, model));
            }
        }
        let session = loaded.iter().find(|(_, name, _, _)| *name == "session");
        if let Some((_, _, _, Some(text))) = session {
            super::model_actions(text)?;
        }
        let mut cases = Vec::new();
        let mut models = Vec::new();
        for (group, name, family, model) in loaded {
            for case in module_cases(name, family, model.as_deref())? {
                let owner = case.fields().family.as_str();
                if self.registered(owner).is_some() || !family_names().any(|f| f == owner) {
                    cases.push(case);
                }
            }
            if let Some(text) = model {
                models.push((group, text));
            }
        }
        Ok(LoadedCases {
            dispatch: self,
            cases,
            models,
        })
    }
}

/// Returns the file at `path` as strict UTF-8 text with each CRLF and each lone CR read as LF. A
/// failed open, read, close or decoding is the refusal `<path>: <error>`.
pub(crate) fn read_model(path: &Path) -> Result<String, Refusal> {
    read_model_closing(path, crate::fixtures::close)
        .map_err(|error| Refusal(format!("{}: {error}", path.display())))
}

pub(super) fn read_model_closing(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    read_opened(File::open(path)?, close)
}

/// Reads `file` to its end, then closes it through `close`, which takes the file whatever the read
/// returned; a failed close is returned ahead of a failed read. The bytes decode as strict UTF-8,
/// with `InvalidData` for any other bytes, and each CRLF and each lone CR becomes LF.
///
/// A packet-mode pipe discards the unread tail of a packet.
/// On a pipe containing only packet-mode writes, a 64 KiB read request can hold any single packet.
pub(super) fn read_opened(
    file: File,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    read_between(file, 0, u64::MAX, close)
}

/// [`read_opened`] on a file of `size` bytes: a read that takes the bytes read past `size` ends the
/// read with `FileTooLarge`, and an end of the file short of `size` ends it with `UnexpectedEof`.
pub(super) fn read_sized(
    file: File,
    size: u64,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    read_between(file, size, size, close)
}

fn read_between(
    mut file: File,
    least: u64,
    most: u64,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 1 << 16];
    let past = |held: usize, n: usize| {
        let read = held
            .checked_add(n)
            .and_then(|read| u64::try_from(read).ok());
        read.is_none_or(|read| read > most)
    };
    let read = loop {
        match file.read(&mut chunk) {
            Ok(0) if u64::try_from(bytes.len()).is_ok_and(|read| read < least) => {
                let shrunk = "the file ended short of its size";
                break Err(io::Error::new(io::ErrorKind::UnexpectedEof, shrunk));
            }
            Ok(0) => break Ok(()),
            Ok(n) if past(bytes.len(), n) => {
                let grown = "the file holds more bytes than its bound";
                break Err(io::Error::new(io::ErrorKind::FileTooLarge, grown));
            }
            Ok(n) if bytes.try_reserve(n).is_err() => break Err(io::ErrorKind::OutOfMemory.into()),
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e),
        }
    };
    close(file)?;
    read?;
    let undecodable = |_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        )
    };
    String::from_utf8(bytes).map(newlines).map_err(undecodable)
}

fn module_cases(name: &str, family: &Family, model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    if name != "join" {
        return (family.module.cases)(model);
    }
    let mut cases = vec![forms::typecheck(name)?];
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
