use std::io::Cursor;

use super::{
    Exposure, Gap, MAP_LIMIT, MAP_LINES, Mapping, OVERFLOW_LIMIT, PROC, Taken, Unusable, Walk,
    barred, exposed, foreign_entry, letters, mapping, placed, planted, taken, unrunnable, writable,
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
        assert_eq!(
            exposed(owner, mode, user, Mapping::Whole),
            expected,
            "{owner} {mode:o}"
        );
    }
    assert_eq!(
        exposed(1000, 0o040_700, 0, Mapping::Whole),
        Some(Exposure::Owned)
    );
    assert_eq!(exposed(0, 0o041_777, 0, Mapping::Whole), None);
    for (owner, mapping) in [
        (0, Mapping::Indistinct { overflow: 0 }),
        (1000, Mapping::Indistinct { overflow: 1000 }),
        (
            65_534,
            Mapping::Partial {
                overflow: 65_534,
                root: true,
            },
        ),
    ] {
        assert_eq!(
            exposed(owner, 0o040_700, user, mapping),
            Some(Exposure::Owned),
            "{mapping:?}"
        );
    }
    assert_eq!(
        exposed(1000, 0o040_700, user, Mapping::Indistinct { overflow: 0 }),
        None
    );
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
        assert_eq!(
            planted(owner, holder, user, Mapping::Whole),
            expected,
            "{shape}"
        );
    }
    assert!(
        planted(1000, 0o041_777, 0, Mapping::Whole),
        "root trusts no other user's link"
    );
    assert!(!planted(0, 0o041_777, 0, Mapping::Whole));
    for (owner, overflow) in [(0, 0), (1000, 1000)] {
        let mapping = Mapping::Indistinct { overflow };
        assert!(planted(owner, 0o041_777, user, mapping), "{mapping:?}");
        assert!(!planted(owner, 0o040_755, user, mapping), "{mapping:?}");
    }
}

/// The walk reads the path's own name and each name on the way, through each link's target: read for a
/// user other than the one who made them, the test's own links are another user's. With the maker's id
/// as the unmapped overflow id, the maker's directories read as root's do in a user namespace that
/// maps the reader alone. A link in a sticky
/// directory that others can write is returned as the path's last name, as a name on the way, after
/// `..`, and behind a link that stands in a private directory.
/// Read for another user with no unmapped id, every path is refused at the first directory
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
    let root = Mapping::Partial {
        overflow: me,
        root: true,
    };
    let linked = |path: std::path::PathBuf| Walk::Foreign(path, Exposure::Linked);
    let private = || Walk::Foreign(shared.join("private"), Exposure::Planted);
    let absent = |path: std::path::PathBuf| Walk::Missing(path, Gap::Absent);
    let looped = |path: std::path::PathBuf| Walk::Missing(path, Gap::Looped);
    let rows = [
        (shared.join("own"), linked(shared.join("own")), "private"),
        (
            shared.join("own/inner"),
            linked(shared.join("own")),
            "private/inner",
        ),
        (
            shared.join("chain"),
            linked(shared.join("chain")),
            "private",
        ),
        (shared.join("private/../own"), private(), "private"),
        (
            closed.join("../shared/own"),
            linked(closed.join("../shared/own")),
            "private",
        ),
        (
            closed.join("through/inner"),
            linked(shared.join("own")),
            "private/inner",
        ),
        (closed.join("direct/inner"), private(), "private/inner"),
        (closed.join("direct"), private(), "private"),
        (shared.join("private/inner"), private(), "private/inner"),
        (shared.join("private"), private(), "private"),
        (
            shared.join("../closed/loop"),
            looped(shared.join("../closed/loop")),
            "",
        ),
        (closed.join("absent"), absent(closed.join("absent")), ""),
        (
            shared.join("absent/inner"),
            absent(shared.join("absent")),
            "",
        ),
        (closed.join("loop/inner"), looped(closed.join("loop")), ""),
    ];
    for (path, expected, named) in rows {
        let own = if named.is_empty() {
            expected.clone()
        } else {
            reached(&shared.join(named))
        };
        assert_eq!(
            foreign_entry(Some(&scratch.0), &path, me, Mapping::Whole),
            Ok(own),
            "{}",
            path.display()
        );
        if me != 0 {
            assert_eq!(
                foreign_entry(Some(&scratch.0), &path, other, root),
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
                foreign_entry(Some(&scratch.0), &path, other, Mapping::Whole),
                Ok(Walk::Foreign(first.clone(), Exposure::Planted)),
                "{}",
                path.display()
            );
        }
    }
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    if me != 0 {
        assert_eq!(
            foreign_entry(Some(&scratch.0), &shared.join("own/inner"), other, root),
            Ok(reached(&shared.join("private/inner")))
        );
    }
}

fn reached(directory: &std::path::Path) -> Walk {
    use std::os::unix::fs::MetadataExt;

    let found = std::fs::symlink_metadata(directory).expect("the directory's status reads");
    assert!(found.is_dir(), "{}", directory.display());
    Walk::Reached {
        owner: found.uid(),
        mode: found.mode(),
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
            row.check == Check::HostStop,
            "{:?}",
            row.check
        );
    }
    let line = unrunnable(Check::HostStop, false).expect("the row is skipped off Linux");
    assert!(line.contains("run on Linux alone"), "{line}");
    assert!(line.contains("the workspace job runs them"), "{line}");
}

/// The texts of the two files in the initial user namespace, in one that maps the pushing user alone,
/// and in one whose second range covers the overflow id.
const OVERFLOW: &str = "65534\n";
const FULL: &str = "         0          0 4294967295\n";
const ALONE: &str = "      1000       1000          1\n";
const RANGES: &str = "         0       1000          1\n         1     100000      65536\n";
const ROOTED: &str = "0 0 1\n1000 1000 1\n";

#[test]
fn the_reading_names_the_overflow_id_and_whether_root_reads_as_it() {
    let user = 1000;
    let partial = |overflow: u32, root: bool| Mapping::Partial { overflow, root };
    let indistinct = |overflow: u32| Mapping::Indistinct { overflow };
    for (shape, overflow, map, owner, expected) in [
        ("the initial namespace", OVERFLOW, FULL, 0, Mapping::Whole),
        (
            "the pushing user alone",
            OVERFLOW,
            ALONE,
            65_534,
            partial(65_534, true),
        ),
        (
            "the pushing user alone, the file's owner reading 0",
            OVERFLOW,
            ALONE,
            0,
            partial(65_534, false),
        ),
        (
            "root and the user, the file's owner reading 0",
            OVERFLOW,
            ROOTED,
            0,
            partial(65_534, false),
        ),
        (
            "a range that ends below the id, the file's owner reading 0",
            OVERFLOW,
            "0 0 65534\n",
            0,
            partial(65_534, false),
        ),
        (
            "a second range that covers the id",
            OVERFLOW,
            RANGES,
            65_534,
            partial(65_534, false),
        ),
        (
            "a range that ends at the id",
            OVERFLOW,
            "0 0 65535\n",
            65_534,
            partial(65_534, false),
        ),
        (
            "a range that starts at the id",
            OVERFLOW,
            "65534 100 1\n1000 1000 1\n",
            65_534,
            partial(65_534, false),
        ),
        (
            "a range that starts above the id",
            OVERFLOW,
            "65535 100 1\n1000 1000 1\n",
            65_534,
            partial(65_534, true),
        ),
        (
            "another overflow id",
            "4242\n",
            ALONE,
            4242,
            partial(4242, true),
        ),
        (
            "an overflow id of 0, the user alone",
            "0\n",
            ALONE,
            0,
            indistinct(0),
        ),
        (
            "an overflow id of 0, root and the user",
            "0\n",
            ROOTED,
            0,
            indistinct(0),
        ),
        (
            "an overflow id equal to the user's, the user alone",
            "1000\n",
            ALONE,
            65_534,
            indistinct(1000),
        ),
        (
            "an overflow id equal to the user's, root and the user",
            "1000\n",
            ROOTED,
            0,
            indistinct(1000),
        ),
        (
            "a map with no line",
            OVERFLOW,
            "",
            65_534,
            indistinct(65_534),
        ),
        (
            "a map that leaves the user out",
            OVERFLOW,
            "0 0 1\n",
            0,
            indistinct(65_534),
        ),
        (
            "an overflow id of 0 with the full map",
            "0\n",
            FULL,
            0,
            Mapping::Whole,
        ),
        (
            "an overflow id equal to the user's with the full map",
            "1000\n",
            FULL,
            0,
            Mapping::Whole,
        ),
        (
            "two ranges that cover every id",
            OVERFLOW,
            "0 0 1000\n1000 1000 4294966295\n",
            0,
            Mapping::Whole,
        ),
    ] {
        assert_eq!(mapping(overflow, map, owner, user), expected, "{shape}");
    }
}

#[test]
fn a_text_of_another_form_reads_as_no_mapping() {
    for (shape, overflow, map) in [
        ("an overflow id with no line feed", "65534", ALONE),
        ("an empty overflow id", "", ALONE),
        ("an overflow id with a sign", "+65534\n", ALONE),
        ("an overflow id past 32 bits", "4294967296\n", ALONE),
        ("an overflow id above the largest id", "4294967295\n", ALONE),
        ("an overflow id of two lines", "65534\n65534\n", ALONE),
        ("an overflow id behind a space", " 65534\n", ALONE),
        ("an overflow id with a leading zero", "065534\n", ALONE),
        ("an overflow id of two zeros", "00\n", ALONE),
        ("a line of two numbers", OVERFLOW, "1000 1000\n"),
        ("a line of four numbers", OVERFLOW, "1000 1000 1 1\n"),
        ("a line with a letter", OVERFLOW, "1000 1000 x\n"),
        ("a line with a sign", OVERFLOW, "1000 1000 +1\n"),
        ("a first id with a leading zero", OVERFLOW, "01000 1000 1\n"),
        ("a length with a leading zero", OVERFLOW, "1000 1000 01\n"),
        ("a line with a tab", OVERFLOW, "1000\t1000 1\n"),
        ("a line with a carriage return", OVERFLOW, "1000 1000 1\r\n"),
        ("an empty line", OVERFLOW, "1000 1000 1\n\n"),
        ("a range of length 0", OVERFLOW, "1000 1000 0\n"),
        ("a last line with no line feed", OVERFLOW, "1000 1000 1"),
        (
            "two ranges that overlap inside the namespace",
            OVERFLOW,
            "1000 1000 2\n1001 2000 1\n",
        ),
        (
            "two ranges that overlap outside the namespace",
            OVERFLOW,
            "1000 1000 2\n2000 1001 1\n",
        ),
        ("one range twice", OVERFLOW, "1000 1000 1\n1000 1000 1\n"),
        (
            "a range that wraps past the largest id",
            OVERFLOW,
            "1 0 4294967295\n",
        ),
        (
            "a range that wraps outside the namespace",
            OVERFLOW,
            "1000 4294967294 2\n",
        ),
        (
            "a first id above the largest id",
            OVERFLOW,
            "4294967295 0 1\n1000 1000 1\n",
        ),
        ("a number past 32 bits", OVERFLOW, "1000 4294967296 1\n"),
    ] {
        assert_eq!(
            mapping(overflow, map, 65_534, 1000),
            Mapping::Unread,
            "{shape}"
        );
    }
    let lines = |count: u32| {
        (0..count)
            .map(|id| format!("{id} {id} 1\n"))
            .collect::<String>()
    };
    let most = u32::try_from(MAP_LINES).expect("the count of lines fits");
    assert_eq!(
        mapping(OVERFLOW, &lines(most), 65_534, 5),
        Mapping::Partial {
            overflow: 65_534,
            root: true
        }
    );
    assert_eq!(
        mapping(OVERFLOW, &lines(most + 1), 65_534, 5),
        Mapping::Unread
    );
}

/// A directory on the way passes for its owner where the pushing user or root owns it. Another owner
/// is refused in a directory of any mode. The one exception is the unmapped overflow id in a
/// directory that its group and other users cannot write: root's directory as a user namespace that
/// maps the pushing user alone reads it.
#[test]
fn a_directory_on_the_way_is_refused_for_an_owner_that_is_neither_the_user_nor_root() {
    use std::os::unix::fs::PermissionsExt;

    let user = 1000;
    for (shape, owner, holder, map, file, expected) in [
        (
            "row 1: another user's directory in a sticky directory everyone can write",
            1001,
            0o041_777,
            FULL,
            0,
            true,
        ),
        (
            "row 2: root's directory read as the unmapped overflow id, in a directory no other \
             account can write",
            65_534,
            0o040_555,
            ALONE,
            65_534,
            false,
        ),
        (
            "row 3: a directory of another account that is no root, in a directory only root can \
             write",
            1001,
            0o040_755,
            FULL,
            0,
            true,
        ),
        (
            "row 4: the pushing user's own directory in a sticky directory everyone can write",
            1000,
            0o041_777,
            FULL,
            0,
            false,
        ),
        (
            "row 5: the account whose id equals the overflow id, with the initial namespace's map",
            65_534,
            0o040_755,
            FULL,
            0,
            true,
        ),
        (
            "row 6: that owner where a range of the map covers the overflow id",
            65_534,
            0o040_755,
            RANGES,
            65_534,
            true,
        ),
        (
            "the unmapped overflow id in a sticky directory everyone can write",
            65_534,
            0o041_777,
            ALONE,
            65_534,
            true,
        ),
        (
            "another account beside the unmapped overflow id",
            1001,
            0o040_755,
            ALONE,
            65_534,
            true,
        ),
        ("root's directory", 0, 0o041_777, FULL, 0, false),
        (
            "the overflow id where the map holds root and the user and the file's owner reads 0",
            65_534,
            0o040_755,
            ROOTED,
            0,
            true,
        ),
        (
            "root's directory under that map",
            0,
            0o040_755,
            ROOTED,
            0,
            false,
        ),
        (
            "the overflow id where the map is 0 0 65534 and the file's owner reads 0",
            65_534,
            0o040_755,
            "0 0 65534\n",
            0,
            true,
        ),
        (
            "the overflow id where the user alone is mapped and the file's owner reads 0",
            65_534,
            0o040_755,
            ALONE,
            0,
            true,
        ),
        (
            "a root directory of another account",
            1001,
            0,
            FULL,
            0,
            true,
        ),
        (
            "a root directory that reads as the unmapped overflow id",
            65_534,
            0,
            ALONE,
            65_534,
            false,
        ),
        (
            "a root directory that reads as the overflow id where root is mapped",
            65_534,
            0,
            ROOTED,
            0,
            true,
        ),
    ] {
        assert_eq!(
            barred(owner, holder, user, mapping(OVERFLOW, map, file, user)),
            expected,
            "{shape}"
        );
    }
    let other = mapping("4242\n", ALONE, 4242, user);
    assert!(
        barred(65_534, 0o040_755, user, other),
        "the exception follows the file's id"
    );
    assert!(!barred(4242, 0o040_755, user, other));
    assert!(
        barred(65_534, 0o040_755, user, Mapping::Unread),
        "a file that cannot be read leaves no exception"
    );
    assert!(
        barred(1000, 0o040_755, 0, Mapping::Whole),
        "root trusts no other user"
    );
    for (owner, overflow) in [(0, 0), (1000, 1000)] {
        let mapping = Mapping::Indistinct { overflow };
        assert!(barred(owner, 0o040_755, user, mapping), "{mapping:?}");
        assert!(barred(owner, 0, user, mapping), "{mapping:?}");
    }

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
    std::fs::write(layout.join("home/file"), "").expect("the file is made");
    let me = crate::ownership::real_uid();
    let other = me + 1;
    let partial = |root: bool| Mapping::Partial { overflow: me, root };
    let refused = |directory: &str| Walk::Foreign(layout.join(directory), Exposure::Planted);
    let missing = |entry: &str, gap: Gap| Walk::Missing(layout.join(entry), gap);
    for (shape, parent, reader, mapping, expected) in [
        (
            "another user's directory in a sticky directory",
            "shared/made/parent",
            other,
            partial(true),
            refused("shared/made"),
        ),
        (
            "the unmapped id's directories to an absent name",
            "closed/tmp/absent",
            other,
            partial(true),
            missing("closed/tmp/absent", Gap::Absent),
        ),
        (
            "the unmapped id's directories in directories no one else can write",
            "home/account/scratch/parent",
            other,
            partial(true),
            reached(&layout.join("home/account/scratch/parent")),
        ),
        (
            "those directories where root is no unmapped account",
            "home/account/scratch/parent",
            other,
            partial(false),
            refused("home"),
        ),
        (
            "another account's directories with no unmapped id",
            "home/account/scratch/parent",
            other,
            Mapping::Whole,
            refused("home"),
        ),
        (
            "another account's directory above a sticky one",
            "closed/tmp/absent",
            other,
            Mapping::Whole,
            refused("closed"),
        ),
        (
            "the pushing user's own directories",
            "shared/made/parent",
            me,
            Mapping::Whole,
            reached(&layout.join("shared/made/parent")),
        ),
        (
            "an absent name on the way",
            "home/absent/scratch/parent",
            me,
            Mapping::Whole,
            missing("home/absent", Gap::Absent),
        ),
        (
            "a file as the last entry",
            "home/file",
            me,
            Mapping::Whole,
            missing("home/file", Gap::Other),
        ),
        (
            "a file on the way",
            "home/file/parent",
            me,
            Mapping::Whole,
            missing("home/file/parent", Gap::Absent),
        ),
    ] {
        if reader == me || me != 0 {
            assert_eq!(
                foreign_entry(Some(layout), &layout.join(parent), reader, mapping),
                Ok(expected),
                "{shape}: {parent}"
            );
        }
    }
}

/// The rows read the host's `/` with its own owner as the overflow id: `/` is refused where root is
/// mapped, passes where root is unmapped, and passes as a trusted prefix.
#[test]
fn the_filesystem_root_is_judged_unless_a_trusted_prefix_holds_it() {
    use std::os::unix::fs::MetadataExt;

    let top = std::path::Path::new("/");
    let found = std::fs::symlink_metadata(top).expect("the root's status reads");
    let me = crate::ownership::real_uid();
    let partial = |root: bool| Mapping::Partial {
        overflow: found.uid(),
        root,
    };
    assert_eq!(
        foreign_entry(None, top, me, partial(false)),
        Ok(Walk::Foreign(top.to_path_buf(), Exposure::Planted))
    );
    assert_eq!(
        foreign_entry(None, top, me, partial(true)),
        Ok(reached(top))
    );
    assert_eq!(
        foreign_entry(Some(top), top, me, partial(false)),
        Ok(reached(top))
    );
    if ![me, 0].contains(&found.uid()) {
        assert_eq!(
            foreign_entry(None, top, me, Mapping::Whole),
            Ok(Walk::Foreign(top.to_path_buf(), Exposure::Planted))
        );
    }
}

pub(in crate::tools::pre_push_checks) fn proc(
    scratch: &std::path::Path,
    name: &str,
    overflow: Option<&[u8]>,
    map: Option<&[u8]>,
) -> std::path::PathBuf {
    let proc = scratch.join(name);
    for (file, bytes) in [("sys/kernel/overflowuid", overflow), ("self/uid_map", map)] {
        let path = proc.join(file);
        std::fs::create_dir_all(path.parent().expect("the file has a directory"))
            .expect("the directory is made");
        if let Some(bytes) = bytes {
            std::fs::write(&path, bytes).expect("the file is written");
        }
    }
    proc
}

#[test]
fn the_reader_gives_the_mapping_of_the_two_files_under_its_directory() {
    let scratch = crate::paths::tests::Scratch::new("user-ids");
    let me = crate::ownership::real_uid();
    let (user, free) = (me + 1, me + 2);
    let alone = format!("{user} {user} 1\n");
    let (own, other) = (format!("{me}\n"), format!("{free}\n"));
    let read = |name: &str, overflow: Option<&str>, map: Option<&str>| {
        let (overflow, map) = (overflow.map(str::as_bytes), map.map(str::as_bytes));
        super::overflow(&proc(&scratch.0, name, overflow, map), user)
    };
    let partial = |overflow: u32, root: bool| Mapping::Partial { overflow, root };
    for (name, overflow, map, expected) in [
        ("root", Some(&own), Some(alone.as_str()), partial(me, true)),
        ("mapped", Some(&other), Some(&alone), partial(free, false)),
        ("whole", Some(&own), Some(FULL), Mapping::Whole),
        (
            "empty",
            Some(&other),
            Some(""),
            Mapping::Indistinct { overflow: free },
        ),
        ("no-overflow", None, Some(&alone), Mapping::Unread),
        ("no-map", Some(&own), None, Mapping::Unread),
        ("neither", None, None, Mapping::Unread),
    ] {
        assert_eq!(
            read(name, overflow.map(String::as_str), map),
            expected,
            "{name}"
        );
    }
}

#[test]
fn the_reader_takes_the_owner_of_the_overflow_file_and_each_file_s_own_limit() {
    let files = |overflow: u32, map: u32| {
        move |name: &str, limit: u64| match (name, limit) {
            ("sys/kernel/overflowuid", OVERFLOW_LIMIT) => Some((OVERFLOW.to_owned(), overflow)),
            ("self/uid_map", MAP_LIMIT) => Some((ALONE.to_owned(), map)),
            _ => None,
        }
    };
    let partial = |root: bool| Mapping::Partial {
        overflow: 65_534,
        root,
    };
    assert_eq!(super::read(files(65_534, 1000), 1000), partial(true));
    assert_eq!(super::read(files(1000, 65_534), 1000), partial(false));
}

/// The test derives the expected reading directly from `/proc/sys/kernel/overflowuid` and
/// `/proc/self/uid_map`.
#[test]
fn the_host_s_two_files_read_as_the_mapping_of_their_text_and_owner() {
    use std::os::unix::fs::MetadataExt;

    let me = crate::ownership::real_uid();
    let (overflow, map) = ("/proc/sys/kernel/overflowuid", "/proc/self/uid_map");
    let read = std::fs::read_to_string;
    let expected = match (read(overflow), read(map), std::fs::metadata(overflow)) {
        (Ok(overflow), Ok(map), Ok(found)) => {
            let expected = mapping(&overflow, &map, found.uid(), me);
            assert_ne!(expected, Mapping::Unread, "{overflow:?} {map:?}");
            if map == FULL {
                assert_eq!(expected, Mapping::Whole);
            }
            expected
        }
        _ => Mapping::Unread,
    };
    assert_eq!(
        cfg!(target_os = "linux"),
        expected != Mapping::Unread,
        "{expected:?}"
    );
    assert_eq!(super::overflow(std::path::Path::new(PROC), me), expected);
}

#[test]
fn a_file_is_read_whole_through_one_descriptor_only_as_a_regular_file_within_its_limit() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    let scratch = crate::paths::tests::Scratch::new("user-id-file");
    let me = crate::ownership::real_uid();
    let at = |name: &str| scratch.0.join(name);
    let most = usize::try_from(MAP_LIMIT).expect("the limit fits");
    for (name, bytes, limit, expected) in [
        ("short", b"65534\n".to_vec(), OVERFLOW_LIMIT, true),
        ("empty", Vec::new(), OVERFLOW_LIMIT, true),
        ("full", vec![b'1'; 16], OVERFLOW_LIMIT, true),
        ("long", vec![b'1'; 17], OVERFLOW_LIMIT, false),
        ("map", vec![b' '; most], MAP_LIMIT, true),
        ("long-map", vec![b' '; most + 1], MAP_LIMIT, false),
        ("bytes", b"65534\xff\n".to_vec(), OVERFLOW_LIMIT, false),
    ] {
        std::fs::write(at(name), &bytes).expect("the file is written");
        let text = String::from_utf8(bytes).ok();
        assert_eq!(
            super::text(&at(name), limit),
            text.filter(|_| expected).map(|text| (text, me)),
            "{name}"
        );
    }
    symlink("short", at("link")).expect("the link is made");
    assert_eq!(
        super::text(&at("link"), OVERFLOW_LIMIT),
        Some(("65534\n".to_owned(), me))
    );
    std::fs::create_dir(at("directory")).expect("the directory is made");
    let fifo =
        std::ffi::CString::new(at("fifo").as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for name in ["directory", "fifo", "absent"] {
        assert_eq!(super::text(&at(name), OVERFLOW_LIMIT), None, "{name}");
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
    let top = "every path passes through /, so push from a host or a user namespace where root or \
               you own /";
    assert_eq!(
        line(exposed("/", Exposure::Planted)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is reached through the directory \
                 /, which another user owns; {top}"
            ),
            2
        )
    );
    let root = Unusable::Exposed {
        parent: "/".into(),
        at: "/".into(),
        exposure: Exposure::Owned,
    };
    assert_eq!(
        line(root),
        (
            format!("pre-push: the scratch directory / is owned by another user; {top}"),
            2
        )
    );
    assert_eq!(
        line(exposed("/", Exposure::Writable)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is reached through /, which is \
                 writable by its group or by other users and has no sticky bit; {advice}"
            ),
            2
        )
    );
    for overflow in [0, 1000] {
        let indistinct = Unusable::Indistinct {
            parent: "/tmp/build/tmp".into(),
            overflow,
        };
        assert_eq!(
            line(indistinct),
            (
                format!(
                    "pre-push: the scratch directory /tmp/build/tmp is refused: this user \
                     namespace leaves user ids unmapped and kernel.overflowuid is {overflow}, so \
                     a directory of an unmapped account reads as root's or yours; set TMPDIR on \
                     a host or in a user namespace that maps your user id and whose \
                     kernel.overflowuid is neither 0 nor that id"
                ),
                2
            )
        );
    }
    for (at, gap, found) in [
        ("/tmp/build", Gap::Absent, "/tmp/build does not exist"),
        (
            "/tmp/build/tmp",
            Gap::Other,
            "/tmp/build/tmp is no directory",
        ),
        (
            "/tmp/link",
            Gap::Looped,
            "the path follows more than 40 links, the last read /tmp/link",
        ),
    ] {
        let missing = Unusable::Missing {
            parent: "/tmp/build/tmp".into(),
            at: at.into(),
            gap,
        };
        assert_eq!(
            line(missing),
            (
                format!(
                    "pre-push-checks: the scratch directory /tmp/build/tmp names no directory: \
                     {found}"
                ),
                1
            )
        );
    }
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
