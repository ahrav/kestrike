use std::path::Path;

use super::bound::complain;
use crate::bind::{
    BOOT_MARK_NAME, BootMarkRefusal, Custody, ESCALATE, HeldMemory, HeldStart, Host, OwnerLock,
    Unguarded, guarded,
};
use crate::native::{DmaObserved, HELD_PAGES};

pub(super) const POOL: &str = "/dev/hugepages";

pub(super) fn unmarked(
    host: &Host,
    lock: &OwnerLock,
    allow_no_iommu: bool,
    observed: impl FnOnce() -> DmaObserved,
) -> Result<(), String> {
    if !allow_no_iommu || observed().frames() != Some(true) {
        return Ok(());
    }
    let shown = host.shown_instance_and_boot();
    let boot = shown.as_ref().map(|(_, boot)| boot.as_str());
    lock.unmarked_boot(boot).map_err(|refused| told(&refused))
}

fn told(refused: &BootMarkRefusal) -> String {
    match refused {
        BootMarkRefusal::Current => format!(
            "{BOOT_MARK_NAME} holds this boot's id: a process may have taken this state directory's device in \
             this boot, and no stop of it was proven; start this state directory's owner once, whose proofs \
             lift the mark, or reboot the host where no owner is set up here"
        ),
        other => other.to_string(),
    }
}

pub(super) fn held_files(
    lock: &OwnerLock,
    admitted: DmaObserved,
) -> Result<Option<HeldStart>, String> {
    (admitted.frames() == Some(true))
        .then(|| lock.held_start(Path::new(POOL)))
        .transpose()
        .map_err(|error| format!("the state directory's name under {POOL}: {error}"))
}

pub(super) fn library_held(files: &HeldStart) -> Result<(), String> {
    let unread = |error| format!("the start's directory under the hugepage pool {POOL}: {error}");
    let made = files.directory().map_err(unread)?;
    // The start's list stands in the directory beside the arena and the library's files, and counts as neither.
    let beside_the_list = made.stands_beside(HELD_PAGES).map_err(unread)?;
    let beside_the_arena = beside_the_list.files.saturating_sub(1);
    if beside_the_arena > 0 {
        return Ok(());
    }
    Err(format!(
        "the native library made no file in {}, so its hugepage memory stands outside the start's files, \
         where a kill gives it back while the controller may still write it; the run attaches nothing: \
         {ESCALATE}",
        made.path().display()
    ))
}

pub(super) fn under_mark<T, E: From<String>>(
    lock: &OwnerLock,
    boot: &str,
    files: Option<HeldStart>,
    steps: impl FnOnce(Option<&HeldStart>) -> Result<T, E>,
) -> Result<T, E> {
    let Some(files) = files else {
        return steps(None);
    };
    let up = |_: &mut &OwnerLock| {
        let ended = steps(Some(&files));
        Custody::Released((ended, files.clear_behind(true)))
    };
    let mut lock = lock;
    match guarded(&mut lock, Some(boot), true, up) {
        Err(Unguarded::Marked(refused)) => Err(told(&refused).into()),
        Err(unlaid) => Err(unlaid.to_string().into()),
        Ok((Custody::Kept(why), _)) => Err(why.into()),
        Ok((Custody::Left((ended, _)), _)) => ended,
        Ok((Custody::Released((ended, cleared)), unlifted)) => {
            if let (Err(error), Some(stay)) = (cleared, files.made().map(HeldMemory::path)) {
                complain(format_args!(
                    "kestrike-soak: the start's files stay in {}: {error}",
                    stay.display()
                ));
            }
            if let Some(unlifted) = unlifted {
                complain(format_args!("kestrike-soak: {unlifted}"));
            }
            ended
        }
    }
}
