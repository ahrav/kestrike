use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::run::{Run, decoded, read, within};
use super::{REJECTED, Stop};
use crate::json::Value;
use crate::text::{Text, text};

/// The most bytes of a listing that a reader of this crate takes. A listing is what the test
/// executable prints for `--list --exact <id>`: one line of the id and seven bytes more for each
/// test of that name, and libtest's count line. The whole listing of the longest id of the
/// committed hardware manifest is under 200 bytes. 1 MiB stands some five thousand times above
/// that, so no listing of such a case meets it, and it holds a read of a listing to that size
/// whatever the executable prints. [`select`] reads its two listings within it, and the
/// hardware lane its listing of a case (`hardware_run/case.rs`).
pub(crate) const LISTING_BYTES: usize = 1 << 20;

/// `select` lists the requested test twice with `executable`, in the run's package root and with no
/// time limit: `<executable> --list --exact <id>` into `list.stdout` and `list.stderr`, then
/// `<executable> --list --exact --ignored <id>` into `list-ignored.stdout` and `list-ignored.stderr`.
/// A line of a listing's output counts where it equals `<id>: test`, the output decoded as UTF-8 with
/// U+FFFD for each invalid sequence and split with `str.splitlines` semantics. Where the first listing
/// has exactly one match and the second at most one, `select` sets the record's `ignored` flag to
/// `true` if the second listing has a match and `false` otherwise, saves the record and returns the
/// flag.
///
/// # Errors
///
/// A listing whose status is not 0 refuses with `<command> exited <status>` ([`REJECTED`]), the
/// command's words joined by spaces, before the next listing. After both listings, a first listing
/// with other than one match or a second with more than one refuses with `<repr of id> matched <n>
/// listed and <m> ignored tests` ([`REJECTED`]). A call ahead of [`Run::open`] or [`Run::resolve`], a
/// test ID or a package root that cannot be encoded, an executable that cannot start, a failed read,
/// a listing that is no regular file or is longer than [`LISTING_BYTES`],
/// and a failed save are faults. Each listing runs as [`supervise()`](super::supervise()) runs a child,
/// and `select` returns its refusals as they stand, with `ignored` as it stood and the record
/// unsaved: a refused output file ([`REJECTED`]) and a recorded signal
/// ([`INTERRUPTED`](super::INTERRUPTED)).
pub fn select(run: &mut Run<'_>, executable: &Path) -> Result<bool, Stop> {
    let test = run.request().test.clone();
    let root = package_root(run, "select")?;
    let program = spelling(run, executable);
    test.to_os()
        .ok_or_else(|| Stop::Fault(text!("select: the test ID holds a surrogate")))?;
    let wanted = text!(test, ": test");
    let mut counts = [0; 2];
    for (count, (name, flag)) in counts
        .iter_mut()
        .zip([("list", None), ("list-ignored", Some("--ignored"))])
    {
        let mut words: Vec<Text> = ["--list", "--exact"].map(Text::from).into();
        words.insert(0, program.clone());
        words.extend(flag.map(Text::from));
        words.push(test.clone());
        let argv: Vec<OsString> = words.iter().map(encoded).collect();
        let (status, out) = within(run, name, &argv, &root, None)?;
        let status = status.expect("a wait with no limit ends with a status");
        if status != 0 {
            return Err(Stop::refused(
                REJECTED,
                text!(Text::join(" ", &words), " exited ", status),
            ));
        }
        *count = counted(&decoded(&read(name, &out, LISTING_BYTES)?), &wanted);
    }
    let [listed, ignored] = counts;
    if listed != 1 || ignored > 1 {
        return Err(Stop::refused(
            REJECTED,
            text!(
                test.repr(),
                " matched ",
                listed,
                " listed and ",
                ignored,
                " ignored tests"
            ),
        ));
    }
    run.record_mut()
        .insert("ignored", Value::Bool(ignored == 1));
    run.save()?;
    Ok(ignored == 1)
}

fn counted(output: &Text, wanted: &Text) -> usize {
    let bytes = output.as_bytes();
    output
        .line_ranges()
        .filter(|range| bytes[range.clone()] == *wanted.as_bytes())
        .count()
}

/// `spelling` is the build's own spelling of the path where that text encodes to `executable`, and
/// the decoding of `executable` otherwise.
pub(super) fn spelling(run: &Run<'_>, executable: &Path) -> Text {
    run.executable()
        .filter(|path| path.to_os().as_deref() == Some(executable.as_os_str()))
        .cloned()
        .unwrap_or_else(|| Text::from_os(executable.as_os_str()))
}

/// `encoded` rests its `expect` on each word being an ASCII literal, the test ID that `to_os` has
/// accepted, or text returned by [`spelling`] that encodes to its `executable` argument.
pub(super) fn encoded(word: &Text) -> OsString {
    word.to_os().expect("a spelled word encodes")
}

/// `package_root` returns a fault that names `step` where the run has no directory or no package
/// root, or where the root holds a surrogate.
pub(super) fn package_root(run: &Run<'_>, step: &str) -> Result<PathBuf, Stop> {
    run.dir_or_fault(step)?;
    let root = run
        .package_root()
        .ok_or_else(|| Stop::Fault(text!(step, ": the run has no package root")))?;
    root.to_os()
        .map(PathBuf::from)
        .ok_or_else(|| Stop::Fault(text!(step, ": the package root holds a surrogate")))
}

#[cfg(test)]
#[path = "select_tests.rs"]
pub(super) mod tests;
