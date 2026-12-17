//! The form of `cell_form.rs` for the cell of the start commit that the baseline's executor is built from. No `mod` line names this file and no build of this tree compiles it: the recipe of that executor copies it over `cell_form.rs` when it lays the module over the start commit's tree. It holds the same functions with the same signatures as `cell_form.rs`, each calling the start commit's form of the cell's item: `guarded`, the judge's guard, `tenures`, the cell's values of a tenure, and `agreed`, which holds for every numbers over this cell. No `cfg`, feature, environment variable or line of a manifest selects a form, so both executors are built with one set of compiler flags. The file holds nothing of the measure.

use std::path::Path;

use super::super::cell::binding::Recorded;
use super::super::cell::measure::{self, Steps, Tenures};
use super::super::cell::owner::Shape;
use super::super::cell::record::Unjudged;

/// The cell's guard of a judge run: `judge` runs only where `kept` says the samples file was published, and its lines stand where the reading of `clock` behind it lies inside `limit_us`. The start commit's cell takes what was kept as a `bool` and states the refusal's words itself.
pub(super) fn guarded(
    kept: bool,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, Unjudged> {
    measure::guarded(kept, judge, clock, limit_us)
}

/// The cell's values of a tenure in the state directory `state`. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read, and the start commit's cell has no member for them. `stand::tenured` takes the same numbers as its own argument and refuses a tenure whose numbers were not read ahead of its bind, and one whose lock holds another directory directly behind it: over this cell that hold is the only one. The numbers name the admitted directory only while their reader holds a descriptor of that directory open, from the read to the tenure's comparison of its lock with them: the numbers of a directory that was removed can pass to another.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    let _ = admitted;
    Tenures {
        state,
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// Whether `of`, the cell's values of a tenure, state the admitted directory by the numbers `admitted`. The start commit's cell holds no member for the numbers, so its values agree with every numbers: `stand::tenured` holds a tenure to the numbers it is handed and to nothing in these values.
pub(super) fn agreed(of: &Tenures<'_>, admitted: (u64, u64)) -> bool {
    let _ = (of, admitted);
    true
}

/// The base of the cases' own directories, which this file holds beside the cell's calls since the two trees differ in it as well: the temporary directory in its canonical form where [`scratch_checked`] takes it. The start commit's crate selects no base with a second place to fall back to, so a temporary directory that the rule refuses ends the case here, with the entry it is refused at.
pub(super) fn scratch_base() -> std::path::PathBuf {
    let temp = std::env::temp_dir();
    scratch_checked(&temp).unwrap_or_else(|entry| {
        let (temp, entry) = (temp.display(), entry.display());
        panic!("the scratch base {temp} is refused at {entry}")
    })
}

/// The canonical form of `base` where only root and the cases' own user can rename an entry on the way to it: each directory from the root of the file system down to that form is owned by root or by that user with no write bit for its group and for others, or is sticky and root's. Where not, the first entry that the rule refuses. The start commit's crate holds no such check, so this form states the rule of the later tree's `scratch::checked` itself: the user is the effective one that `/proc/self/status` states, and every base is refused where the kernel's overflow user could be read as that user or as root.
pub(super) fn scratch_checked(base: &Path) -> Result<std::path::PathBuf, std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;
    let number = |text: &str| text.trim().parse::<u32>().ok();
    let (status, overflow) = ("/proc/self/status", "/proc/sys/kernel/overflowuid");
    let stated = std::fs::read_to_string(status).ok().and_then(|text| {
        let ids = text.lines().find_map(|line| line.strip_prefix("Uid:"))?;
        number(ids.split_whitespace().nth(1)?)
    });
    let owner = stated.ok_or_else(|| PathBuf::from(status))?;
    let unmapped = std::fs::read_to_string(overflow).ok();
    match unmapped.as_deref().and_then(number) {
        Some(id) if id != owner && id != 0 => {}
        _ => return Err(PathBuf::from(overflow)),
    }
    let canonical = std::fs::canonicalize(base).map_err(|_| base.to_owned())?;
    let chain: Vec<&Path> = canonical.ancestors().collect();
    for entry in chain.into_iter().rev() {
        let meta = std::fs::symlink_metadata(entry).map_err(|_| entry.to_owned())?;
        let private = (meta.uid() == 0 || meta.uid() == owner) && meta.mode() & 0o022 == 0;
        let sticky_root = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
        if !meta.is_dir() || !(private || sticky_root) {
            return Err(entry.to_owned());
        }
    }
    Ok(canonical)
}
