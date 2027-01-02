//! The ABI observed by a C caller: the header's compiled records and the shipped exports.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

#[expect(
    dead_code,
    reason = "the records program does not link the shared library"
)]
mod shipped;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use shipped::{crate_dir, output};

/// Each case owns its probe and any files to which it applies a stored patch.
struct CaseDir(PathBuf);

impl CaseDir {
    fn new() -> Self {
        Self(shipped::own_dir("c-abi"))
    }

    fn plant(&self, file: &str, patch: &str) -> PathBuf {
        let copy = self.0.join("crates/kestrike-c").join(file);
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::copy(crate_dir().join(file), &copy).unwrap();
        // Even when Cargo's target directory is inside the checkout, git must
        // apply relative to this directory, not the enclosing repository.
        output(
            Command::new("git")
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("GIT_CEILING_DIRECTORIES", self.0.parent().unwrap())
                .current_dir(&self.0)
                .arg("apply")
                .arg(crate_dir().join("tests/abi/plants").join(patch)),
        );
        copy
    }
}

impl Drop for CaseDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove the case's files");
    }
}

#[path = "c_abi/exports.rs"]
mod exports;

mod records {
    use super::*;

    /// Whether this build's rows are held to the committed file, which holds
    /// the rows of an AArch64 build. The one test of the architecture: on
    /// another one no case compares a compiled row with a committed one.
    const COMMITTED_HERE: bool = cfg!(target_arch = "aarch64");

    fn committed_rows() -> String {
        fs::read_to_string(crate_dir().join("tests/abi/layout.aarch64"))
            .expect("read the checkout's AArch64 layout")
    }

    fn compiled_rows(own: &CaseDir, include: &Path) -> String {
        let binary = own.0.join("records");
        output(
            Command::new("cc")
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic", "-I"])
                .arg(include)
                .arg(crate_dir().join("tests/c_abi/records.c"))
                .arg("-o")
                .arg(&binary),
        );
        output(Command::new(binary).env_clear())
    }

    /// First unequal pair, keeping the newline and representing EOF by an empty slice.
    fn compare<'a>(pinned: &'a str, rows: &'a str) -> Result<(), (&'a str, &'a str)> {
        let mut pinned = pinned.split_inclusive('\n');
        for row in rows.split_inclusive('\n') {
            let wanted = pinned.next().unwrap_or("");
            if wanted != row {
                return Err((wanted, row));
            }
        }
        pinned.next().map_or(Ok(()), |missing| Err((missing, "")))
    }

    /// On AArch64 the rows the program prints equal the committed rows, in
    /// order and through the end of both. On another architecture the case
    /// compares no row: it compiles the program against the checkout's
    /// header under the same flags and runs it to its end, so a pass there
    /// is no comparison with the committed rows. What fails there is the
    /// compile, on a record or a member the program names and the header
    /// lacks or on a member under a type outside the program's list, or
    /// the run.
    #[test]
    fn c_records_match_the_committed_rows() {
        let rows = compiled_rows(&CaseDir::new(), &crate_dir().join("include"));
        if COMMITTED_HERE {
            assert_eq!(
                compare(&committed_rows(), &rows),
                Ok(()),
                "(committed row, C row)"
            );
        }
    }

    /// Holds the same on every architecture, since it reads the committed
    /// file and the comparison alone and compiles nothing. Against the
    /// committed rows, the same rows without the last one are unequal at
    /// that row beside an end, and with the last one repeated at an end
    /// beside that row.
    #[test]
    fn a_missing_or_extra_last_row_is_reported() {
        let pinned = committed_rows();
        let last = pinned
            .split_inclusive('\n')
            .next_back()
            .expect("a last row");
        let shorter = pinned.strip_suffix(last).unwrap();
        assert_eq!(compare(&pinned, shorter), Err((last, "")));
        let longer = format!("{pinned}{last}");
        assert_eq!(compare(&pinned, &longer), Err(("", last)));
    }

    /// Compiles the program against a copy of the header under `patch`. On
    /// AArch64 the first unequal pair against the committed rows is
    /// `(wanted, changed)`. On another architecture the program is also
    /// compiled against the checkout's header on that host, and the first
    /// unequal pair of the two builds' rows is a pair of rows that open with
    /// `member`, the words ahead of a row's offset.
    fn check_plant(patch: &str, member: &str, wanted: &str, changed: &str) {
        let own = CaseDir::new();
        let header = own.plant("include/kestrike.h", patch);
        let rows = compiled_rows(&own, header.parent().unwrap());
        if COMMITTED_HERE {
            assert_eq!(compare(&committed_rows(), &rows), Err((wanted, changed)));
        } else {
            let unplanted = compiled_rows(&own, &crate_dir().join("include"));
            let (before, after) = compare(&unplanted, &rows).expect_err("the plant changes a row");
            assert!(
                before.starts_with(member) && after.starts_with(member),
                "({before:?}, {after:?}) are no rows of {member:?}"
            );
        }
    }

    /// The stored plant that widens `ttl_ms` of `kestrike_put` reads red. On
    /// AArch64 the member's committed row stands beside its row at the wider
    /// type. On another architecture the first rows that differ between the
    /// build against the checkout's header and the one against the planted
    /// header are both that member's.
    #[test]
    fn a_wider_lifetime_changes_the_member_row() {
        check_plant(
            "a-member-widened-in-the-header.patch",
            "field kestrike_put ttl_ms ",
            "field kestrike_put ttl_ms offset 40 width 4 type uint32_t\n",
            "field kestrike_put ttl_ms offset 40 width 8 type uint64_t\n",
        );
    }

    /// The stored plant that exchanges the first two members of
    /// `kestrike_stop_report` reads red. On AArch64 the committed row of
    /// `outcome_present` stands beside its row at the second member's
    /// offset. On another architecture the first rows that differ between
    /// the build against the checkout's header and the one against the
    /// planted header are both that member's.
    #[test]
    fn exchanging_presence_members_changes_the_offset() {
        check_plant(
            "two-members-exchanged-in-the-header.patch",
            "field kestrike_stop_report outcome_present ",
            "field kestrike_stop_report outcome_present offset 0 width 4 type uint32_t\n",
            "field kestrike_stop_report outcome_present offset 4 width 4 type uint32_t\n",
        );
    }
}
