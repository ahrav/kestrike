use std::path::Path;

use super::bound::complain;
use crate::bind::{Custody, HeldMemory, HeldStart, Host, OwnerLock, guarded};
use crate::native::DmaObserved;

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
    lock.unmarked_boot(boot)
        .map_err(|refused| refused.to_string())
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
        Err(refused) => Err(refused.to_string().into()),
        Ok((Custody::Kept(why), _)) => Err(why.into()),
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
