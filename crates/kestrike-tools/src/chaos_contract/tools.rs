//! Receipts of these chaos tools name the build digest of a library directory under
//! `crates/kestrike-tools/src/`.

use sha2::{Digest as _, Sha256};

use crate::chaos_contract::projection::Input;
use crate::chaos_contract::values::under;
use crate::json::Text;
use crate::python::hex;
use crate::tools;

/// The package's directory below the repository's top; a build digest's paths are relative to it.
pub const PACKAGE: &str = "crates/kestrike-tools";

/// `kept` returns `false` when `judges::files(library)` returns `None`; otherwise it checks `frozen`
/// against each hashed path below the repository's top, as `judges::below_top` gives it.
pub fn kept(library: &str, frozen: &[Text]) -> bool {
    crate::judges::files(library).is_some_and(|files| {
        files
            .iter()
            .all(|path| under(&Text::from(crate::judges::below_top(path)), frozen))
    })
}

/// When a ledger row names a judge tool, `judge_files` returns the hashed paths of the judges'
/// library in the order of its digest's lines, each below the repository's top as
/// `judges::below_top` gives it.
pub fn judge_files() -> impl Iterator<Item = Text> {
    let files = crate::judges::files("chaos_judges").unwrap_or_default();
    files
        .iter()
        .map(|path| Text::from(crate::judges::below_top(path)))
}

pub fn unfrozen(frozen: &[Text]) -> Option<Text> {
    judge_files().find(|path| !under(path, frozen))
}

const LIBRARIES: [(&str, &str); 8] = [
    (tools::chaos_judge_figure::NAME, "chaos_judges"),
    (tools::chaos_judge_invariant::NAME, "chaos_judges"),
    (tools::chaos_judge_ordering_validity::NAME, "chaos_judges"),
    (tools::chaos_judge_reach::NAME, "chaos_judges"),
    (tools::chaos_judge_reach_validity::NAME, "chaos_judges"),
    (tools::chaos_judge_validity::NAME, "chaos_judges"),
    (tools::chaos_reach_probe::NAME, "chaos_harness"),
    (tools::chaos_run_scenario::NAME, "chaos_harness"),
];

/// `library` gives the directory under `src/` whose build digest a receipt names for `tool`, or `None`
/// for a name outside the chaos tools.
pub fn library(tool: &Text) -> Option<&'static str> {
    LIBRARIES
        .iter()
        .find(|(name, _)| tool.as_bytes() == name.as_bytes())
        .map(|(_, library)| *library)
}

/// `judge_tool` holds for the six judge tools, whose library is `chaos_judges`. A ledger row's judge
/// command starts with one of them or with a script's path.
pub fn judge_tool(tool: &Text) -> bool {
    library(tool) == Some("chaos_judges")
}

pub fn judge_tools() -> impl Iterator<Item = &'static str> {
    LIBRARIES
        .iter()
        .filter(|(_, library)| *library == "chaos_judges")
        .map(|(name, _)| *name)
}

/// `directory` is the library's directory as a path below the repository's top, with a trailing
/// slash, as `frozen_paths` names a directory.
pub fn directory(library: &str) -> Text {
    Text::from(format!("{PACKAGE}/src/{library}/"))
}

/// `digest_line` gives one line of a build digest's input: a SHA-256 in lowercase hexadecimal, two
/// spaces, `path` relative to the package's directory and a line feed. The SHA-256 is of `data`,
/// the file's bytes, or for a path that `projection::Input::of` names, of that projection of
/// `data`. It gives `None` where the projection refuses `data`.
pub fn digest_line(path: &str, data: &[u8]) -> Option<String> {
    let digest: [u8; 32] = match Input::of(path) {
        None => Sha256::digest(data).into(),
        Some(input) => input.sha256(data).ok()?,
    };
    Some(format!("{}  {path}\n", hex(&digest)))
}

/// `digest_of` computes a build digest over `files`, the hashed paths relative to the package's
/// directory in digest-line order. Until the first `None`, `digest_of` calls `bytes` in that order
/// with the path below the repository's top that `judges::below_top` gives for it, and
/// gives `None` where a read or [`digest_line`] gives none.
pub fn digest_of<S: AsRef<str>>(
    files: &[S],
    mut bytes: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Option<String> {
    let mut lines = String::new();
    for path in files {
        let path = path.as_ref();
        let data = bytes(&crate::judges::below_top(path))?;
        lines.push_str(&digest_line(path, &data)?);
    }
    Some(hex(&Sha256::digest(lines.as_bytes())))
}
