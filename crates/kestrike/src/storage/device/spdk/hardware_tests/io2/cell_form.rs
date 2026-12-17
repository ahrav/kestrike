//! The module's calls of the cell's items whose form differs between the two trees the module is built in, each as one function that takes what both forms need, but for one method of the cell's `Reads`, which is a macro that the kind's impl expands (`forward_located!`). It holds three such functions, `guarded`, the judge's guard, `tenures`, the cell's values of a tenure, and `agreed`, whether those values state the admitted directory by the numbers a tenure is asked with, and beside them the forward of `located`, which is that macro, with the case of that forward. Two more functions call no item of the cell: `scratch_base`, the base of the cases' own directories, and `scratch_checked`, the rule such a base is held to, call this tree's crate, which the two trees differ in as they do in the cell. This file is the form for this tree's cell and crate, and the module's `mod` line names it. `cell_form.start.rs` holds the same functions with the same signatures, and the macro, for the cell and the crate of the start commit that the baseline's executor is built from, and the recipe of that executor copies it over this file when it lays the module over that tree. No `cfg`, feature, environment variable or line of a manifest selects a form, so both executors are built with one set of compiler flags. Every other file of the module calls these functions and writes none of these calls itself. The file holds nothing of the measure.

use std::path::Path;

use super::super::cell::binding::Recorded;
use super::super::cell::measure::{self, Steps, Tenures};
use super::super::cell::owner::Shape;
use super::super::cell::record::Unjudged;

/// The refusal of a judge run whose samples file was not published, in the words the start commit's cell states for it.
const UNPUBLISHED: &str = "the samples file was not published";

/// The cell's guard of a judge run: `judge` runs only where `kept` says the samples file was published, and its lines stand where the reading of `clock` behind it lies inside `limit_us`. This tree's cell takes what was kept as a result that holds the refusal's words, and the start commit's cell takes it as a `bool` and states the words itself: the refusal reads the same over both.
pub(super) fn guarded(
    kept: bool,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, Unjudged> {
    let kept = kept.then_some(()).ok_or_else(|| UNPUBLISHED.to_owned());
    measure::guarded(kept, judge, clock, limit_us)
}

/// The cell's values of a tenure in the state directory `state`. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read. This tree's cell has a member for them, which its own tenure holds its lock to, and the start commit's cell has none. Where the numbers were not read the member holds zeros, and no step reads them: `stand::tenured` reads the numbers itself, from the open descriptor of that directory it is lent, and refuses ahead of its bind, ahead of every step that takes these values, a tenure it reads none for and one whose values state other numbers than it read. Over the start commit's cell that hold of `stand::tenured` is the only one. The numbers handed here pin nothing by themselves: the tenure is held to the directory behind the descriptor that `stand::tenured` is lent, which stands open through its comparisons, and these numbers have to agree with the ones read there.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    Tenures {
        state,
        admitted: admitted.unwrap_or_default(),
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// Whether `of`, the cell's values of a tenure, state the admitted directory by the numbers `admitted`. This tree's cell holds the numbers in a member, so values that were built for one directory are told from a tenure that is asked for in another; the start commit's cell holds none, and its form agrees with every numbers.
pub(super) fn agreed(of: &Tenures<'_>, admitted: (u64, u64)) -> bool {
    of.admitted == admitted
}

/// The base of the cases' own directories, which this file holds beside the cell's calls since the two trees differ in it as well: the crate's selection for the scratch trees of its tests, which is the temporary directory in its canonical form where [`scratch_checked`] takes it and a checked directory under the home directory where not. The start commit's tree holds no such selection, and its form takes the temporary directory where the same rule takes it and ends the case where not.
pub(super) fn scratch_base() -> std::path::PathBuf {
    crate::bind::fixture::temp_base()
}

/// The canonical form of `base` where only root and the cases' own user can rename an entry on the way to it: each directory from the root of the file system down to that form is owned by root or by that user with no write bit for its group and for others, or is sticky and root's. Where not, the error is one of three paths: the file of the kernel's overflow user, `/proc/sys/kernel/overflowuid`, where its text is not one user ID followed by one newline or names that user or root, since an owner the kernel reports by that ID could then be read as that user's or as root's; `base` as it was handed, where it has no canonical form; and otherwise the first entry, from the root of the file system down to the canonical form, that cannot be read, is no directory or that the rule refuses. This tree's crate holds the rule as `scratch::checked`, which this form hands the calling thread's effective user; the start commit's tree holds none, and its form states the same rule itself.
pub(super) fn scratch_checked(base: &Path) -> Result<std::path::PathBuf, std::path::PathBuf> {
    crate::scratch::checked(base, crate::bind::fixture::euid())
}

/// The forward of `Reads::located`, which the kind's `Reads` impl in `admission.rs` expands as its last item; it is a macro since a method joins an impl only as an item of that impl. This tree's `Reads` holds `located`, which the read behind a release asks for the serial's controller. The binder answers it from its host's typed failure, which states a model or a PCI pair that could not be read as unread, and the read then checks the listing and asks again. The trait's default takes the failure from `resolved`'s text, which states neither as unread, and the read would end at that answer. The start commit's `Reads` ends at `resolved`, and its form of this macro expands to no item.
macro_rules! forward_located {
    () => {
        fn located(
            &self,
            serial: &str,
        ) -> Result<super::super::cell::binding::Resolved, super::super::cell::measure::Unlocated> {
            super::super::cell::measure::Reads::located(&self.0, serial)
        }
    };
}
pub(super) use forward_located;

mod located_tests {
    use super::super::super::cell::binding::{BOOT, Binder, Host, INSTANCE};
    use super::super::super::cell::measure::{MODEL, Reads};
    use super::super::admission::Io2;
    use super::super::tenure_tests::Dir;

    /// The kind's steps answer `located` for a serial whose controller's model cannot be read as the binder does: unread by the model's name and not absent, so the read behind a release checks the listing and asks again, where the answer taken from `resolved`'s text would end it.
    #[test]
    fn the_kind_s_steps_locate_a_controller_of_an_unread_model_as_the_binder_does() {
        const SERIAL: &str = "vol0123456789abcdef0";
        let (root, state) = (Dir::new(), Dir::new());
        let host = Host::rooted(root.path(), INSTANCE, BOOT);
        let function = host.sys().join("bus/pci/devices/0000:00:1f.0");
        let controller = host.sys().join("class/nvme/nvme1");
        std::fs::create_dir_all(&function).unwrap();
        std::fs::create_dir_all(&controller).unwrap();
        std::fs::write(controller.join("serial"), format!("{SERIAL:<20}\n")).unwrap();
        std::os::unix::fs::symlink(&function, controller.join("device")).unwrap();
        let binder = Binder::new(host.clone(), state.path().to_owned());
        let steps = Io2::over(Binder::new(host, state.path().to_owned()));
        let binder_s = Reads::located(&binder, SERIAL).err();
        let unread = binder_s
            .as_ref()
            .and_then(|unlocated| unlocated.unread.as_deref());
        assert_eq!(unread, Some(MODEL), "premise: {binder_s:?}");
        assert!(binder_s.as_ref().is_some_and(|unlocated| !unlocated.absent));
        assert_eq!(Reads::located(&steps, SERIAL).err(), binder_s);
    }
}

/// The serial that the kernel shows at `path`, an attribute below the sysfs root `sys`, as the cell's `shown_identity` reads it: one final line feed and the trailing ASCII spaces are taken off and every other byte stays, a leading space, a tab and a second line feed among them, so a caller compares the text whole with a probed serial. The start form of this file states the same read itself, since the start commit's cell has no such item.
pub(super) fn serial_shown(sys: &Path, path: &Path) -> Option<String> {
    measure::shown_identity(sys, path)
}
