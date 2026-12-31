//! The starts of the outputs. Each is started by the path Cargo's message names, with one word,
//! an empty environment, no standard input and its standard error on the null device, and the
//! run waits for its end with no limit of its own. An output but the owner's answers
//! `--version` with its name and the build's commit, and `format-set` with a set under the
//! digest this tool computed over its file. The owner is started once, with `format-set`, for
//! its refusal alone.
//!
//! PRINT-FORM: a print counts where it is the form line `format-set=1`, the digest line
//! `executable-sha256=` with the output's digest, and one family row or more, each line ended
//! by a line feed. A row is `family=<name> reads=<low>-<high> writes=<low>-<high>`: a name of
//! ASCII letters and digits, which no other row of the print holds, and four numbers below
//! 2^32, each `0` or digits that open with no `0`, each range low to high. The inspector's
//! reader of a record refuses every other line of a set, so the writer takes no other.

use std::path::Path;
use std::process::Stdio;

use super::OWNER;
use super::outputs::Output;
use crate::environ::Environ;
use crate::git::spawned;

/// The exit status and the standard output of the start of the file at `path` with the one
/// word `word`; none for a start that fails, an end that is not read and an end by a signal.
fn answered(path: &Path, word: &str) -> Option<(i32, Vec<u8>)> {
    let started = spawned(&Environ::new(), path, |output| {
        output.arg(word).stdin(Stdio::null());
        output.stdout(Stdio::piped()).stderr(Stdio::null());
        Ok(())
    });
    let ended = started.ok()?.wait_with_output().ok()?;
    Some((ended.status.code()?, ended.stdout))
}

/// The number `text` spells: `0`, or digits that open with no `0`, below 2^32.
fn number(text: &str) -> Option<u32> {
    let spelled = text == "0" || !text.starts_with('0');
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    (spelled && digits).then(|| text.parse().ok())?
}

/// The family's name of the row `line`, where the line is a row of PRINT-FORM.
fn family(line: &str) -> Option<&str> {
    let (name, ranges) = line.strip_prefix("family=")?.split_once(" reads=")?;
    let (reads, writes) = ranges.split_once(" writes=")?;
    let upward = |range: &str| {
        let (low, high) = range.split_once('-')?;
        (number(low)? <= number(high)?).then_some(())
    };
    upward(reads)?;
    upward(writes)?;
    let named = !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric());
    named.then_some(name)
}

/// The rows of the print `text` under `digest`, each with its line feed, where the text is a
/// print of PRINT-FORM whose digest line states `digest`.
pub(crate) fn rows<'t>(text: &'t str, digest: &str) -> Option<&'t str> {
    let rows = text.strip_prefix("format-set=1\nexecutable-sha256=")?;
    let rows = rows.strip_prefix(digest)?.strip_prefix('\n')?;
    let mut names = Vec::new();
    for line in rows.strip_suffix('\n')?.split('\n') {
        let name = family(line)?;
        if names.contains(&name) {
            return None;
        }
        names.push(name);
    }
    Some(rows)
}

/// The print of each output but the owner's, in the order of `outputs`: the output's name and
/// the whole text it printed for `format-set`. Or the refusals' lines: for an output that does
/// not answer `--version` at status 0 with its name and `commit` as its first line; for one
/// whose answer to `format-set` is no print of PRINT-FORM at status 0 under its own digest;
/// for one whose rows are other than those of the first print; and for an owner that answers
/// `format-set` otherwise than with status 2 and an empty standard output.
pub(super) fn printed(
    outputs: &[Output],
    commit: &str,
) -> Result<Vec<(&'static str, String)>, Vec<String>> {
    let (mut prints, mut refusals) = (Vec::<(&'static str, String)>::new(), Vec::new());
    // The first print's output and rows, which each later print's rows are held to.
    let mut first: Option<(&str, String)> = None;
    for output in outputs {
        let name = output.name;
        let set = answered(&output.path, "format-set");
        if name == OWNER {
            if !matches!(&set, Some((2, printed)) if printed.is_empty()) {
                refusals.push(format!(
                    "refused: the output {name} answers format-set otherwise than with status 2 \
                     and an empty standard output, the refusal of a default build: a set from it \
                     shows a lab build"
                ));
            }
            continue;
        }
        let stated = format!("{name} {commit}\n");
        let version = answered(&output.path, "--version");
        if !matches!(&version, Some((0, text)) if text.starts_with(stated.as_bytes())) {
            refusals.push(format!(
                "refused: the output {name} does not answer --version with status 0 and {name} \
                 {commit} first"
            ));
        }
        let text = set
            .filter(|(status, _)| *status == 0)
            .and_then(|(_, printed)| String::from_utf8(printed).ok());
        let own = text
            .as_deref()
            .and_then(|text| rows(text, &output.digest))
            .map(str::to_owned);
        let (Some(text), Some(own)) = (text, own) else {
            refusals.push(format!(
                "refused: the output {name} prints no format set at status 0 under the SHA-256 \
                 of its file"
            ));
            continue;
        };
        match &first {
            None => first = Some((name, own)),
            Some((first, rows)) if *rows != own => refusals.push(format!(
                "refused: the format set of {name} holds other rows than the set of {first}"
            )),
            Some(_) => {}
        }
        prints.push((name, text));
    }
    match refusals.is_empty() {
        true => Ok(prints),
        false => Err(refusals),
    }
}
