use std::io::Cursor;

use super::{
    Exposure, Taken, Unusable, barred, exposed, foreign_entry, letters, placed, planted, taken,
    unmapped, unrunnable, writable,
};
use crate::hook::{Check, ORDER};

/// A directory another user than the real user and root owns is refused whatever its mode, the sticky
/// bit included; a directory the real user or root owns is refused with a group or other write bit and no
/// sticky bit, and passes with the sticky bit or with neither write bit. A directory above it is judged
/// by those bits alone.
#[test]
fn a_scratch_parent_is_judged_by_its_owner_and_then_its_write_and_sticky_bits() {
    let user = 1000;
    for (owner, mode, expected) in [
        (1000, 0o040_700, None),
        (1000, 0o040_755, None),
        (1000, 0o040_750, None),
        (1000, 0o041_777, None),
        (1000, 0o041_770, None),
        (1000, 0o040_777, Some(Exposure::Writable)),
        (1000, 0o040_770, Some(Exposure::Writable)),
        (1000, 0o040_702, Some(Exposure::Writable)),
        (0, 0o041_777, None),
        (0, 0o040_755, None),
        (0, 0o040_777, Some(Exposure::Writable)),
        (0, 0o040_775, Some(Exposure::Writable)),
        (1001, 0o040_700, Some(Exposure::Owned)),
        (1001, 0o040_755, Some(Exposure::Owned)),
        (1001, 0o041_777, Some(Exposure::Owned)),
        (1001, 0o040_777, Some(Exposure::Owned)),
        (65_534, 0o041_777, Some(Exposure::Owned)),
    ] {
        assert_eq!(exposed(owner, mode, user), expected, "{owner} {mode:o}");
    }
    assert_eq!(exposed(1000, 0o040_700, 0), Some(Exposure::Owned));
    assert_eq!(exposed(0, 0o041_777, 0), None);
    for (mode, expected) in [
        (0o040_755, false),
        (0o040_555, false),
        (0o041_777, false),
        (0o041_775, false),
        (0o040_777, true),
        (0o040_775, true),
        (0o040_757, true),
    ] {
        assert_eq!(writable(mode), expected, "{mode:o}");
    }
}

/// A link is refused by its owner and its directory's mode together: one that another user than the
/// real user and root owns, in a directory whose group or every user can write. The user's own link
/// and root's pass there, and a link in a directory that only its owner can write passes whoever owns
/// it: root's link beside a root-owned name, as `/tmp` is on macOS, and the same link where root reads
/// as another id, as in a user namespace that maps the real user alone.
#[test]
fn a_link_is_judged_by_its_owner_where_others_can_write_its_directory() {
    let user = 1000;
    for (shape, owner, holder, expected) in [
        (
            "another user's link in a sticky shared directory",
            1001,
            0o041_777,
            true,
        ),
        ("the user's own link there", 1000, 0o041_777, false),
        ("root's link there", 0, 0o041_777, false),
        (
            "another user's link where the group alone can write",
            1001,
            0o041_770,
            true,
        ),
        (
            "root's link in a directory nobody else can write",
            0,
            0o040_755,
            false,
        ),
        (
            "that link where root reads as another id",
            65_534,
            0o040_755,
            false,
        ),
        (
            "another user's link in that user's own directory",
            1001,
            0o040_700,
            false,
        ),
        (
            "root read as another id in a sticky shared directory",
            65_534,
            0o041_777,
            true,
        ),
    ] {
        assert_eq!(planted(owner, holder, user), expected, "{shape}");
    }
    assert!(
        planted(1000, 0o041_777, 0),
        "root trusts no other user's link"
    );
    assert!(!planted(0, 0o041_777, 0));
}

/// The walk reads the path's own name and each name on the way, through each link's target: read for a
/// user other than the one who made them, the test's own links are another user's. With the maker's id
/// as the unmapped overflow id, the maker's directories read as root's do in a user namespace that
/// maps the reader alone. A link in a sticky
/// directory that others can write is returned as the path's last name, as a name on the way, after
/// `..`, and behind a link that stands in a private directory; a link in a private directory, an
/// absent name and a link that names itself return none, and so does every path read for the links'
/// owner. Read for another user with no unmapped id, every path is refused at the first directory
/// below the layout's root.
#[test]
fn the_walk_returns_the_first_entry_another_user_owns_in_a_shared_directory() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("foreign-link");
    let (shared, closed) = (scratch.0.join("shared"), scratch.0.join("closed"));
    for (directory, mode) in [(&shared, 0o1777), (&closed, 0o700)] {
        std::fs::create_dir(directory).expect("the directory is made");
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    std::fs::create_dir_all(shared.join("private/inner")).expect("the directories are made");
    symlink("private", shared.join("own")).expect("the link is made");
    symlink("own", shared.join("chain")).expect("the link is made");
    symlink(shared.join("private"), closed.join("direct")).expect("the link is made");
    symlink(shared.join("own"), closed.join("through")).expect("the link is made");
    symlink("loop", closed.join("loop")).expect("the link is made");
    let me = crate::ownership::real_uid();
    let other = me + 1;
    let linked = |path: std::path::PathBuf| Some((path, Exposure::Linked));
    let private = Some((shared.join("private"), Exposure::Planted));
    let rows = [
        (shared.join("own"), linked(shared.join("own"))),
        (shared.join("own/inner"), linked(shared.join("own"))),
        (shared.join("chain"), linked(shared.join("chain"))),
        (shared.join("private/../own"), private.clone()),
        (
            closed.join("../shared/own"),
            linked(closed.join("../shared/own")),
        ),
        (closed.join("through/inner"), linked(shared.join("own"))),
        (closed.join("direct/inner"), private.clone()),
        (closed.join("direct"), private.clone()),
        (shared.join("private/inner"), private.clone()),
        (shared.join("private"), private),
        (shared.join("../closed/loop"), None),
        (closed.join("absent"), None),
        (shared.join("absent/inner"), None),
        (closed.join("loop/inner"), None),
    ];
    for (path, expected) in rows {
        assert_eq!(
            foreign_entry(&scratch.0, &path, me, None),
            Ok(None),
            "{}",
            path.display()
        );
        if me != 0 {
            assert_eq!(
                foreign_entry(&scratch.0, &path, other, Some(me)),
                Ok(expected),
                "{}",
                path.display()
            );
            let first = if path.starts_with(&shared) {
                &shared
            } else {
                &closed
            };
            assert_eq!(
                foreign_entry(&scratch.0, &path, other, None),
                Ok(Some((first.clone(), Exposure::Planted))),
                "{}",
                path.display()
            );
        }
    }
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    if me != 0 {
        assert_eq!(
            foreign_entry(&scratch.0, &shared.join("own/inner"), other, Some(me)),
            Ok(None)
        );
    }
}

#[test]
fn letters_pass_over_each_byte_at_or_above_222_and_draw_across_reads() {
    let mut first = vec![222, 255, 221, 0, 1, 2, 3, 4, 5, 6];
    first.resize(32, 222);
    assert_eq!(&letters(&mut Cursor::new(first)).unwrap(), b"_abcdefg");
    let mut split = vec![222; 29];
    split.extend([0, 1, 2]);
    split.extend([3, 4, 5, 6, 7]);
    split.resize(64, 255);
    assert_eq!(&letters(&mut Cursor::new(split)).unwrap(), b"abcdefgh");
    let mut short = vec![255; 32];
    short.extend([0; 8]);
    assert!(letters(&mut Cursor::new(short)).is_err());
}

#[test]
fn off_linux_the_host_stop_row_alone_is_skipped_with_its_line() {
    for row in ORDER {
        assert_eq!(unrunnable(row.check, true), None, "{:?}", row.check);
        let skipped = unrunnable(row.check, false);
        assert_eq!(
            skipped.is_some(),
            matches!(row.check, Check::HostStop | Check::Replay),
            "{:?}",
            row.check
        );
    }
    let line = unrunnable(Check::HostStop, false).expect("the row is skipped off Linux");
    assert!(line.contains("run on Linux alone"), "{line}");
    assert!(line.contains("the workspace job runs them"), "{line}");
    let line = unrunnable(Check::Replay, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the chaos receipt replay runs on Linux alone, so this host does not run it"
    );
}

/// The texts of the two files in the initial user namespace, in one that maps the pushing user alone,
/// and in one whose second range covers the overflow id.
const OVERFLOW: &str = "65534\n";
const FULL: &str = "         0          0 4294967295\n";
const ALONE: &str = "      1000       1000          1\n";
const RANGES: &str = "         0       1000          1\n         1     100000      65536\n";

#[test]
fn the_unmapped_id_is_the_overflow_id_that_no_range_of_the_map_covers() {
    for (shape, overflow, map, expected) in [
        ("the initial namespace", OVERFLOW, FULL, None),
        ("the pushing user alone", OVERFLOW, ALONE, Some(65_534)),
        ("a second range that covers the id", OVERFLOW, RANGES, None),
        ("another overflow id", "4242\n", ALONE, Some(4242)),
        ("a map with no line", OVERFLOW, "", Some(65_534)),
        (
            "a range that ends below the id",
            OVERFLOW,
            "0 0 65534\n",
            Some(65_534),
        ),
        ("a range that ends at the id", OVERFLOW, "0 0 65535\n", None),
        (
            "a range that starts at the id",
            OVERFLOW,
            "65534 100 1\n",
            None,
        ),
        (
            "a range that starts above the id",
            OVERFLOW,
            "65535 100 1\n",
            Some(65_534),
        ),
        (
            "a range whose start and length sum past 32 bits",
            OVERFLOW,
            "1 0 4294967295\n",
            None,
        ),
        ("an overflow id with no line feed", "65534", ALONE, None),
        ("an empty overflow id", "", ALONE, None),
        ("an overflow id with a sign", "+65534\n", ALONE, None),
        ("an overflow id past 32 bits", "4294967296\n", ALONE, None),
        ("an overflow id of two lines", "65534\n65534\n", ALONE, None),
        ("a line of two numbers", OVERFLOW, "1000 1000\n", None),
        ("a line of four numbers", OVERFLOW, "1000 1000 1 1\n", None),
        ("a line with a letter", OVERFLOW, "1000 1000 x\n", None),
        ("an empty line", OVERFLOW, "1000 1000 1\n\n", None),
    ] {
        assert_eq!(unmapped(overflow, map), expected, "{shape}");
    }
}

/// A directory on the way passes for its owner where the pushing user or root owns it. Another owner
/// is refused in a directory of any mode. The one exception is the unmapped overflow id in a
/// directory that its group and other users cannot write: root's directory as a user namespace that
/// maps the pushing user alone reads it.
#[test]
fn a_directory_on_the_way_is_refused_for_an_owner_that_is_neither_the_user_nor_root() {
    use std::os::unix::fs::PermissionsExt;

    let user = 1000;
    for (shape, owner, holder, map, expected) in [
        (
            "row 1: another user's directory in a sticky directory everyone can write",
            1001,
            0o041_777,
            FULL,
            true,
        ),
        (
            "row 2: root's directory read as the unmapped overflow id, in a directory no other \
             account can write",
            65_534,
            0o040_555,
            ALONE,
            false,
        ),
        (
            "row 3: a directory of another account that is no root, in a directory only root can \
             write",
            1001,
            0o040_755,
            FULL,
            true,
        ),
        (
            "row 4: the pushing user's own directory in a sticky directory everyone can write",
            1000,
            0o041_777,
            FULL,
            false,
        ),
        (
            "row 5: the account whose id equals the overflow id, with the initial namespace's map",
            65_534,
            0o040_755,
            FULL,
            true,
        ),
        (
            "row 6: that owner where a range of the map covers the overflow id",
            65_534,
            0o040_755,
            RANGES,
            true,
        ),
        (
            "the unmapped overflow id in a sticky directory everyone can write",
            65_534,
            0o041_777,
            ALONE,
            true,
        ),
        (
            "another account beside the unmapped overflow id",
            1001,
            0o040_755,
            ALONE,
            true,
        ),
        ("root's directory", 0, 0o041_777, FULL, false),
    ] {
        assert_eq!(
            barred(owner, holder, user, unmapped(OVERFLOW, map)),
            expected,
            "{shape}"
        );
    }
    assert!(
        barred(65_534, 0o040_755, user, unmapped("4242\n", ALONE)),
        "the exception follows the file's id"
    );
    assert!(!barred(4242, 0o040_755, user, unmapped("4242\n", ALONE)));
    assert!(
        barred(65_534, 0o040_755, user, None),
        "a file that cannot be read leaves no exception"
    );
    assert!(
        barred(1000, 0o040_755, 0, None),
        "root trusts no other user"
    );

    let scratch = crate::paths::tests::Scratch::new("foreign-entry");
    let layout = &scratch.0;
    for (directory, mode) in [
        ("shared", 0o1777),
        ("shared/made", 0o755),
        ("shared/made/parent", 0o700),
        ("closed", 0o755),
        ("closed/tmp", 0o1777),
        ("closed/tmp/parent", 0o700),
        ("home", 0o755),
        ("home/account", 0o755),
        ("home/account/scratch", 0o700),
        ("home/account/scratch/parent", 0o700),
    ] {
        let path = layout.join(directory);
        std::fs::create_dir(&path).expect("the directory is made");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let me = crate::ownership::real_uid();
    let other = me + 1;
    let refused = |directory: &str| Some((layout.join(directory), Exposure::Planted));
    for (shape, parent, reader, id, expected) in [
        (
            "another user's directory in a sticky directory",
            "shared/made/parent",
            other,
            Some(me),
            refused("shared/made"),
        ),
        (
            "the unmapped id's directories to an absent name",
            "closed/tmp/absent",
            other,
            Some(me),
            None,
        ),
        (
            "the unmapped id's directories in directories no one else can write",
            "home/account/scratch/parent",
            other,
            Some(me),
            None,
        ),
        (
            "another account's directories with no unmapped id",
            "home/account/scratch/parent",
            other,
            None,
            refused("home"),
        ),
        (
            "another account's directory above a sticky one",
            "closed/tmp/absent",
            other,
            None,
            refused("closed"),
        ),
        (
            "the pushing user's own directories",
            "shared/made/parent",
            me,
            None,
            None,
        ),
    ] {
        if reader == me || me != 0 {
            assert_eq!(
                foreign_entry(layout, &layout.join(parent), reader, id),
                Ok(expected),
                "{shape}: {parent}"
            );
        }
    }
}

#[test]
fn each_refusal_s_line_names_the_directory_and_the_entry_it_is_refused_for() {
    let line = |unusable: Unusable| unusable.line().expect("the refusal has a line");
    let advice = "set TMPDIR to a directory that you own and only you can write";
    let exposed = |at: &str, exposure| Unusable::Exposed {
        parent: "/tmp/build/tmp".into(),
        at: at.into(),
        exposure,
    };
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Planted)),
        (
            "pre-push: the scratch directory /tmp/build/tmp is reached through the directory \
             /tmp/build, which another user owns; set TMPDIR to a directory outside /tmp/build \
             that you own and only you can write"
                .to_owned(),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Linked)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is reached through the link \
                 /tmp/build, which another user owns; {advice}"
            ),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Writable)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is reached through /tmp/build, which \
                 is writable by its group or by other users and has no sticky bit; {advice}"
            ),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build/tmp", Exposure::Owned)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is owned by another user; {advice}"
            ),
            2
        )
    );
    for (state, words) in [
        (Taken::Link, "is a link"),
        (Taken::Other, "is no directory"),
        (Taken::Owned, "is owned by another user"),
        (
            Taken::Writable,
            "is writable by its group or by other users",
        ),
    ] {
        let taken = Unusable::Taken {
            at: "/work/target/pre-push.d".into(),
            state,
        };
        assert_eq!(
            line(taken),
            (
                format!(
                    "pre-push: the worktree directory /work/target/pre-push.d {words}; remove \
                     it, and the next push makes it"
                ),
                2
            )
        );
    }
    assert_eq!(Unusable::Cancelled(143).line(), Err(143));
    assert_eq!(
        Unusable::Fault("x: y".to_owned()).line(),
        Ok(("pre-push-checks: x: y".to_owned(), 1))
    );
}

#[test]
fn the_tool_s_directory_is_used_only_as_the_user_s_own_directory_that_no_one_else_can_write() {
    let user = 1000;
    for (link, directory, owner, mode, expected) in [
        (false, true, 1000, 0o040_700, None),
        (false, true, 1000, 0o040_755, None),
        (false, true, 1000, 0o040_770, Some(Taken::Writable)),
        (false, true, 1000, 0o041_777, Some(Taken::Writable)),
        (false, true, 1000, 0o040_702, Some(Taken::Writable)),
        (false, true, 1001, 0o040_700, Some(Taken::Owned)),
        (false, true, 1001, 0o040_770, Some(Taken::Owned)),
        (false, true, 0, 0o040_700, Some(Taken::Owned)),
        (false, false, 1000, 0o100_600, Some(Taken::Other)),
        (false, false, 1001, 0o100_666, Some(Taken::Other)),
        (true, false, 1000, 0o120_777, Some(Taken::Link)),
        (true, true, 1001, 0o120_777, Some(Taken::Link)),
    ] {
        assert_eq!(
            taken(link, directory, owner, mode, user),
            expected,
            "{link} {directory} {owner} {mode:o}"
        );
    }
    assert_eq!(taken(false, true, 0, 0o040_700, 0), None);
}

#[test]
fn a_tip_stands_under_the_checkout_only_for_a_cargo_row_that_runs_on_this_host() {
    for row in ORDER {
        assert_eq!(
            placed(row.check, true),
            row.check == Check::HostStop,
            "{:?}",
            row.check
        );
        assert!(!placed(row.check, false), "{:?}", row.check);
    }
}
