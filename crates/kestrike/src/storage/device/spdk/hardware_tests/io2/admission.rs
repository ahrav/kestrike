//! The admission of the kind word `io2`. The kind's steps are the binder's own, so its device is found, bound, attached and released exactly as a volume of the binder's kind `ebs`.

use std::path::Path;

use super::super::cell::binding::{
    self, Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound,
};
use super::super::cell::measure::{Left, Reads, Steps, Untenured};
use super::super::cell::owner::Cpus;
use crate::native::Environment;

pub(crate) const KIND: &str = "io2";

/// The steps of the kind `io2`: each is the binder's, and `attached` admits the word `io2` alone.
pub(crate) struct Io2(Binder);

impl Io2 {
    pub(crate) fn over(binder: Binder) -> Self {
        Self(binder)
    }
}

impl Reads for Io2 {
    fn host(&self) -> &Host {
        Reads::host(&self.0)
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        Reads::held(&self.0, lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Reads::resolved(&self.0, serial)
    }

    super::cell_form::forward_located!();
}

impl Steps for Io2 {
    fn attached(&self, kind: &str) -> Result<(), String> {
        match kind == KIND {
            true => Ok(()),
            false => Err(format!("kind {kind}: this entry measures {KIND} alone")),
        }
    }

    fn state_dir(&self) -> &Path {
        Steps::state_dir(&self.0)
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        Steps::bind(&self.0, serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        Steps::bound(&self.0, state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        Steps::release(&self.0, serial, whole, left)
    }
}

/// `admitted` returns the kind's steps over a binder of `host` and `state` where the workload's kind word is `io2` and the variables name no ENI, and the refusal's reason otherwise. It writes nothing.
pub(crate) fn admitted(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    host: Host,
    state: &Path,
    word: &str,
) -> Result<Io2, String> {
    binding::without_eni(var)?;
    let steps = Io2::over(Binder::new(host, state.to_owned()));
    steps.attached(word).map(|()| steps)
}
