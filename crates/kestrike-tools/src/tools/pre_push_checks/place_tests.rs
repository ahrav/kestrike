use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::super::worktree::{Mapping, Reading, Root, host_reading, mapping};
use super::{
    Facts, Fault, Kind, Place, Seen, Stand, allowed, directory, entry, screened, sentence, unlisted,
};
use crate::ownership::{SHARED, real_uid};
use crate::paths::tests::Scratch;

const USER: u32 = 1000;
const GROUP: u32 = 100;

/// The tests use the highest group ID below the kernel-reserved `u32::MAX` to distinguish the
/// overflow group from `GROUP`.
const OVERFLOW_GROUP: u32 = u32::MAX - 1;

/// `apart_group` is a stand-in overflow group id that differs from the runner's own group id, which
/// the layouts' directories carry: [`OVERFLOW_GROUP`], or the id below it for a runner of that group.
fn apart_group() -> u32 {
    // SAFETY: `getegid` always succeeds.
    if unsafe { libc::getegid() } == OVERFLOW_GROUP {
        OVERFLOW_GROUP - 1
    } else {
        OVERFLOW_GROUP
    }
}

fn read_as(mapping: Mapping) -> Reading {
    Reading {
        mapping,
        root: Some(0),
        group: Some(apart_group()),
    }
}

fn facts(owner: u32, group: u32, mode: u32) -> Facts {
    Facts { owner, group, mode }
}

#[test]
fn a_directory_is_judged_by_the_rule_of_where_it_stands() {
    let top = facts(USER, GROUP, 0o040_775);
    let closed = facts(USER, GROUP, 0o040_755);
    for (stand, found, top, expected) in [
        (Stand::Top, facts(USER, GROUP, 0o040_700), top, None),
        (Stand::Top, facts(USER, GROUP, 0o040_775), top, None),
        (Stand::Top, facts(USER, 7, 0o042_775), top, None),
        (
            Stand::Top,
            facts(USER, GROUP, 0o040_777),
            top,
            Some(Fault::Others),
        ),
        (
            Stand::Top,
            facts(USER, GROUP, 0o041_777),
            top,
            Some(Fault::Others),
        ),
        (
            Stand::Top,
            facts(USER, GROUP, 0o041_775),
            top,
            Some(Fault::Barred),
        ),
        (
            Stand::Top,
            facts(USER, GROUP, 0o040_765),
            top,
            Some(Fault::Barred),
        ),
        (
            Stand::Top,
            facts(USER, GROUP, 0o040_720),
            top,
            Some(Fault::Barred),
        ),
        (Stand::Top, facts(USER, GROUP, 0o041_755), top, None),
        (Stand::Top, facts(USER, GROUP, 0o040_745), top, None),
        (Stand::Top, facts(USER, GROUP, 0o040_770), top, None),
        (
            Stand::Top,
            facts(USER, GROUP, 0o040_702),
            top,
            Some(Fault::Others),
        ),
        (
            Stand::Top,
            facts(1001, GROUP, 0o040_700),
            top,
            Some(Fault::Owned),
        ),
        (
            Stand::Top,
            facts(0, GROUP, 0o040_700),
            top,
            Some(Fault::Owned),
        ),
        (Stand::Below, facts(USER, GROUP, 0o040_775), top, None),
        (Stand::Below, facts(USER, GROUP, 0o040_755), top, None),
        (Stand::Below, facts(USER, GROUP, 0o040_700), closed, None),
        (
            Stand::Below,
            facts(USER, GROUP, 0o040_775),
            closed,
            Some(Fault::Wider),
        ),
        (
            Stand::Below,
            facts(USER, GROUP, 0o040_777),
            top,
            Some(Fault::Wider),
        ),
        (
            Stand::Below,
            facts(USER, GROUP, 0o040_757),
            top,
            Some(Fault::Wider),
        ),
        (
            Stand::Below,
            facts(USER, 7, 0o040_775),
            top,
            Some(Fault::Grouped),
        ),
        (
            Stand::Below,
            facts(USER, 7, 0o040_755),
            closed,
            Some(Fault::Grouped),
        ),
        (
            Stand::Below,
            facts(USER, 7, 0o040_777),
            top,
            Some(Fault::Wider),
        ),
        (
            Stand::Below,
            facts(1001, GROUP, 0o040_755),
            top,
            Some(Fault::Owned),
        ),
        (
            Stand::Below,
            facts(0, GROUP, 0o040_755),
            top,
            Some(Fault::Owned),
        ),
        (Stand::Own, facts(USER, GROUP, 0o040_700), top, None),
        (Stand::Own, facts(USER, 7, 0o040_755), top, None),
        (
            Stand::Own,
            facts(USER, GROUP, 0o040_770),
            top,
            Some(Fault::Foreign),
        ),
        (
            Stand::Own,
            facts(USER, GROUP, 0o040_702),
            top,
            Some(Fault::Foreign),
        ),
        (
            Stand::Own,
            facts(0, GROUP, 0o040_700),
            top,
            Some(Fault::Foreign),
        ),
        (Stand::Outside, facts(USER, GROUP, 0o040_755), top, None),
        (Stand::Outside, facts(0, 0, 0o040_755), top, None),
        (
            Stand::Outside,
            facts(USER, GROUP, 0o040_775),
            top,
            Some(Fault::Foreign),
        ),
        (
            Stand::Outside,
            facts(0, 0, 0o041_777),
            top,
            Some(Fault::Foreign),
        ),
        (
            Stand::Outside,
            facts(1001, GROUP, 0o040_755),
            top,
            Some(Fault::Foreign),
        ),
    ] {
        assert_eq!(
            directory(stand, found, top, USER, read_as(Mapping::Whole)),
            expected,
            "{stand:?} {found:?} under {top:?}"
        );
    }
    assert_eq!(
        directory(
            Stand::Outside,
            facts(0, 0, 0o040_755),
            top,
            0,
            read_as(Mapping::Whole)
        ),
        None
    );
}

#[test]
fn a_link_or_an_entry_outside_the_checkout_is_the_user_s_own_with_no_shared_write_bit() {
    let link = facts(USER, GROUP, 0o120_777);
    for (link, target, expected) in [
        (link, facts(USER, GROUP, 0o100_644), None),
        (link, facts(USER, 7, 0o100_600), None),
        (link, facts(USER, GROUP, 0o100_664), Some(Fault::Foreign)),
        (link, facts(USER, GROUP, 0o100_602), Some(Fault::Foreign)),
        (link, facts(1001, GROUP, 0o100_644), Some(Fault::Foreign)),
        (link, facts(0, 0, 0o100_644), Some(Fault::Foreign)),
        (
            facts(0, 0, 0o120_777),
            facts(USER, GROUP, 0o100_644),
            Some(Fault::Foreign),
        ),
    ] {
        assert_eq!(entry(link, target, USER), expected, "{link:?} {target:?}");
    }
}

fn seen(owner: u32, group: u32, mode: u32, kind: Kind) -> Seen {
    Seen {
        facts: facts(owner, group, mode),
        kind,
        device: 1,
        listed: Some(false),
    }
}

#[test]
fn a_group_write_bit_on_an_entry_passes_only_where_every_condition_of_the_allowance_holds() {
    let top = seen(USER, GROUP, 0o040_775, Kind::Directory);
    let cargo = seen(USER, GROUP, 0o040_775, Kind::Directory);
    let config = seen(USER, GROUP, 0o100_664, Kind::File { links: 1 });
    assert!(allowed(top, &[cargo, config], USER));
    assert!(allowed(top, &[config], USER));
    assert!(allowed(top, &[cargo], USER));
    let setgid = Seen {
        facts: facts(USER, GROUP, 0o042_775),
        ..top
    };
    assert!(allowed(setgid, &[cargo, config], USER));
    assert!(!allowed(top, &[], USER));
    let with = |change: fn(&mut Seen)| {
        let mut changed = top;
        change(&mut changed);
        changed
    };
    for (name, changed) in [
        ("another owner", with(|top| top.facts.owner = 1001)),
        ("no group write", with(|top| top.facts.mode = 0o040_755)),
        ("no group search", with(|top| top.facts.mode = 0o040_765)),
        ("sticky", with(|top| top.facts.mode = 0o041_775)),
        ("an access list", with(|top| top.listed = Some(true))),
        ("an unread list", with(|top| top.listed = None)),
        ("no directory", with(|top| top.kind = Kind::Other)),
    ] {
        assert!(!allowed(changed, &[cargo, config], USER), "the top: {name}");
    }
    let object = |change: fn(&mut Seen)| {
        let mut changed = config;
        change(&mut changed);
        changed
    };
    for (name, changed) in [
        ("another owner", object(|seen| seen.facts.owner = 1001)),
        ("root's", object(|seen| seen.facts.owner = 0)),
        (
            "others can write",
            object(|seen| seen.facts.mode = 0o100_666),
        ),
        ("another group", object(|seen| seen.facts.group = 7)),
        (
            "two links",
            object(|seen| seen.kind = Kind::File { links: 2 }),
        ),
        ("no file", object(|seen| seen.kind = Kind::Other)),
        ("another device", object(|seen| seen.device = 2)),
        ("an access list", object(|seen| seen.listed = Some(true))),
        ("an unread list", object(|seen| seen.listed = None)),
    ] {
        assert!(!allowed(top, &[cargo, changed], USER), "the object: {name}");
        if name != "two links" && name != "no file" {
            let mut between = cargo;
            between.facts = Facts {
                mode: cargo.facts.mode,
                ..changed.facts
            };
            between.device = changed.device;
            between.listed = changed.listed;
            if changed.facts.mode & 0o002 != 0 {
                between.facts.mode |= 0o002;
            }
            assert!(
                !allowed(top, &[between, config], USER),
                "the directory on the way: {name}"
            );
        }
    }
    let file_on_the_way = seen(USER, GROUP, 0o100_664, Kind::File { links: 1 });
    assert!(!allowed(top, &[file_on_the_way, config], USER));
}

struct Layout {
    scratch: Scratch,
    top: PathBuf,
}

impl Layout {
    fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        // SAFETY: `getegid` always succeeds.
        let own = unsafe { libc::getegid() };
        let reported = fs::metadata(&scratch.0)
            .expect("the scratch directory reads")
            .gid();
        if reported != own {
            std::os::unix::fs::chown(&scratch.0, None, Some(own)).expect("the group is set");
        }
        fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o700))
            .expect("the mode is set");
        let top = scratch.0.join("top");
        let layout = Self { scratch, top };
        for (name, mode) in [
            ("top", 0o700),
            ("top/target", 0o755),
            ("top/target/tools", 0o755),
            ("top/target/pre-push.d", 0o700),
        ] {
            layout.directory(name, mode);
        }
        layout
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    fn directory(&self, name: &str, mode: u32) {
        let path = self.at(name);
        fs::create_dir(&path).expect("the directory is made");
        self.mode(name, mode);
    }

    fn mode(&self, name: &str, mode: u32) {
        fs::set_permissions(self.at(name), fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }

    fn file(&self, name: &str, mode: u32) {
        fs::write(self.at(name), "").expect("the file is written");
        self.mode(name, mode);
    }

    fn place(&self) -> Place {
        Place::read(
            &self.top,
            &self.top.join("target/pre-push.d/tree"),
            &self.top.join("target/tools"),
        )
        .expect("the layout resolves")
    }

    fn faults(&self) -> Vec<(String, Fault)> {
        self.faults_as(read_as(Mapping::Whole))
    }

    fn faults_as(&self, reading: Reading) -> Vec<(String, Fault)> {
        self.place()
            .faults(real_uid(), reading)
            .expect("the layout reads")
            .into_iter()
            .filter_map(|(path, fault)| {
                let inside = path.strip_prefix(&self.scratch.0).ok()?;
                Some((inside.to_string_lossy().into_owned(), fault))
            })
            .collect()
    }
}

fn named(name: &str, fault: Fault) -> Vec<(String, Fault)> {
    vec![(name.to_owned(), fault)]
}

#[test]
fn a_group_id_that_reads_as_the_overflow_group_id_passes_no_group_write_bit() {
    let top = facts(USER, GROUP, 0o040_775);
    let reading = |group: Option<u32>| Reading {
        group,
        ..read_as(Mapping::Whole)
    };
    let below = |mode: u32, group: Option<u32>| {
        let found = facts(USER, GROUP, mode);
        directory(Stand::Below, found, top, USER, reading(group))
    };
    let unmapped = cfg!(target_os = "linux").then_some(Fault::Unmapped);
    assert_eq!(below(0o040_775, Some(OVERFLOW_GROUP)), None);
    assert_eq!(below(0o040_775, Some(GROUP)), unmapped);
    assert_eq!(below(0o040_775, None), unmapped);
    assert_eq!(below(0o040_755, Some(GROUP)), None);
    assert_eq!(
        directory(Stand::Top, top, top, USER, reading(Some(GROUP))),
        None
    );
    let layout = Layout::new("place-overflow-group");
    layout.directory("top/.cargo", 0o775);
    layout.file("top/.cargo/config.toml", 0o664);
    layout.mode("top", 0o775);
    layout.mode("top/target", 0o775);
    let own = fs::metadata(layout.at("top")).expect("the top reads").gid();
    let apart = apart_group();
    assert_ne!(
        own, apart,
        "the stand-in differs from the runner's group id"
    );
    let refused: Vec<(String, Fault)> = ["top/target", "top/.cargo", "top/.cargo/config.toml"]
        .iter()
        .map(|name| ((*name).to_owned(), Fault::Unmapped))
        .collect();
    for group in [Some(own), None] {
        let faults = layout.faults_as(reading(group));
        if cfg!(target_os = "linux") {
            assert_eq!(faults, refused, "{group:?}");
        }
    }
    let mapped = layout.faults_as(reading(Some(apart)));
    assert!(
        !mapped.iter().any(|(_, fault)| *fault == Fault::Unmapped),
        "{mapped:?}"
    );
    let line = sentence(
        "/work".as_ref(),
        &[("/work/target".into(), Fault::Unmapped)],
    )
    .expect("the fault has a sentence");
    assert_eq!(
        line,
        "its group can write /work/target, and the group id of the checkout's top /work is the \
         kernel's overflow group id or that id cannot be read from \
         /proc/sys/kernel/overflowgid, so the id can stand for more than one group of the host; \
         clear the group write bit of each named path. Where that file can be read, a checkout \
         whose group id differs from the id in it passes too"
    );
}

#[test]
fn the_checkout_s_own_directories_are_judged_by_the_top() {
    let layout = Layout::new("place-own");
    assert_eq!(layout.faults(), []);
    layout.mode("top/target", 0o775);
    assert_eq!(layout.faults(), named("top/target", Fault::Wider));
    layout.mode("top", 0o775);
    assert_eq!(layout.faults(), []);
    layout.mode("top/target/tools", 0o777);
    assert_eq!(layout.faults(), named("top/target/tools", Fault::Wider));
    layout.mode("top/target/tools", 0o775);
    layout.mode("top/target/pre-push.d", 0o770);
    assert_eq!(
        layout.faults(),
        named("top/target/pre-push.d", Fault::Foreign)
    );
    layout.mode("top/target/pre-push.d", 0o700);
    layout.mode("top", 0o1775);
    assert_eq!(layout.faults(), named("top", Fault::Barred));
    layout.mode("top", 0o777);
    assert_eq!(layout.faults(), named("top", Fault::Others));
    layout.mode("top", 0o775);
    layout.mode("", 0o770);
    assert_eq!(layout.faults(), named("", Fault::Foreign));
}

#[cfg(target_os = "linux")]
#[test]
fn a_cargo_or_rustup_entry_is_judged_in_each_directory_above_the_worktree() {
    let layout = Layout::new("place-entries");
    layout.directory("top/.cargo", 0o755);
    layout.file("top/.cargo/config.toml", 0o644);
    layout.file("top/target/rust-toolchain.toml", 0o644);
    layout.file("top/target/pre-push.d/rust-toolchain", 0o600);
    assert_eq!(layout.faults(), []);
    layout.mode("top/.cargo/config.toml", 0o664);
    assert_eq!(
        layout.faults(),
        named("top/.cargo/config.toml", Fault::Unallowed)
    );
    layout.mode("top", 0o775);
    if super::listed(&layout.at("top")) != Some(false) {
        eprintln!(
            "skipped: the file system of the layout cannot report that an entry carries no \
             access list, so the row gives no entry its group's write bit here"
        );
        return;
    }
    assert_eq!(layout.faults(), []);
    layout.mode("top/.cargo", 0o775);
    layout.mode("top/target", 0o775);
    layout.mode("top/target/rust-toolchain.toml", 0o664);
    assert_eq!(layout.faults(), []);
    layout.mode("top/target/rust-toolchain.toml", 0o644);
    layout.mode("top/target", 0o755);
    layout.mode("top/.cargo", 0o777);
    assert_eq!(
        layout.faults(),
        [
            ("top/.cargo".to_owned(), Fault::Foreign),
            ("top/.cargo/config.toml".to_owned(), Fault::Unallowed)
        ]
    );
    layout.mode("top/.cargo", 0o775);
    for barred in [0o1775, 0o765] {
        layout.mode("top", barred);
        assert_eq!(
            layout.faults(),
            [
                ("top".to_owned(), Fault::Barred),
                ("top/.cargo".to_owned(), Fault::Unallowed),
                ("top/.cargo/config.toml".to_owned(), Fault::Unallowed)
            ],
            "{barred:o}"
        );
    }
    layout.mode("top", 0o2775);
    assert_eq!(layout.faults(), []);
    layout.mode("top", 0o775);
    fs::hard_link(
        layout.at("top/.cargo/config.toml"),
        layout.at("top/second-name"),
    )
    .expect("the second link is made");
    assert_eq!(
        layout.faults(),
        named("top/.cargo/config.toml", Fault::Unallowed)
    );
    fs::remove_file(layout.at("top/second-name")).expect("the second link is removed");
    assert_eq!(layout.faults(), []);
    let strict = crate::ownership::foreign_toolchain_paths(&layout.at("top/target/pre-push.d"))
        .expect("the layout reads");
    for accepted in ["top", "top/.cargo", "top/.cargo/config.toml"] {
        assert!(
            strict.contains(&layout.at(accepted)),
            "the shared test still names {accepted}: {strict:?}"
        );
    }
    layout.mode("top/target/pre-push.d/rust-toolchain", 0o666);
    assert_eq!(
        layout.faults(),
        named("top/target/pre-push.d/rust-toolchain", Fault::Foreign)
    );
    layout.mode("top/target/pre-push.d/rust-toolchain", 0o600);
    layout.file("rust-toolchain.toml", 0o664);
    assert_eq!(
        layout.faults(),
        named("rust-toolchain.toml", Fault::Foreign)
    );
    fs::remove_file(layout.at("rust-toolchain.toml")).expect("the entry is removed");
    symlink("absent", layout.at("top/rust-toolchain")).expect("the link is made");
    assert_eq!(layout.faults(), named("top/rust-toolchain", Fault::Linked));
}

#[test]
fn an_entry_at_or_below_the_top_that_another_user_owns_is_foreign() {
    let layout = Layout::new("place-owner");
    layout.directory("top/.cargo", 0o755);
    layout.file("top/.cargo/config.toml", 0o644);
    layout.file("top/target/rust-toolchain.toml", 0o644);
    let place = layout.place();
    let me = real_uid();
    let entries = |user: u32| -> Vec<(PathBuf, Fault)> {
        place
            .faults(user, read_as(Mapping::Whole))
            .expect("the layout reads")
            .into_iter()
            .filter(|(path, _)| {
                path.strip_prefix(&layout.top).is_ok_and(|below| {
                    below.starts_with(".cargo") || below.ends_with("rust-toolchain.toml")
                })
            })
            .collect()
    };
    assert_eq!(entries(me), []);
    assert_eq!(
        entries(me + 1),
        [
            (layout.at("top/target/rust-toolchain.toml"), Fault::Foreign),
            (layout.at("top/.cargo"), Fault::Foreign),
            (layout.at("top/.cargo/config.toml"), Fault::Foreign),
        ]
    );
}

#[test]
fn only_an_absent_attribute_reads_as_no_access_list() {
    let absent = Err(Some(libc::ENODATA));
    for unsupported in [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENODATA] {
        assert_eq!(
            unlisted(absent, Err(Some(unsupported))),
            Some(false),
            "{unsupported}"
        );
    }
    for second in [
        Ok(()),
        Err(Some(libc::EACCES)),
        Err(Some(libc::EIO)),
        Err(None),
    ] {
        assert_eq!(
            unlisted(absent, second),
            None,
            "no POSIX list beside an NFSv4 probe of {second:?}"
        );
        assert_eq!(unlisted(Ok(()), second), Some(true), "{second:?}");
    }
    assert_eq!(unlisted(Ok(()), Err(Some(libc::ENOTSUP))), Some(true));
    for unread in [
        Some(libc::ENOTSUP),
        Some(libc::EOPNOTSUPP),
        Some(libc::EACCES),
        Some(libc::ERANGE),
        None,
    ] {
        for second in [Err(Some(libc::ENOTSUP)), Err(Some(libc::ENODATA)), Ok(())] {
            assert_eq!(unlisted(Err(unread), second), None, "{unread:?} {second:?}");
        }
    }
    let top = seen(USER, GROUP, 0o040_775, Kind::Directory);
    let config = seen(USER, GROUP, 0o100_664, Kind::File { links: 1 });
    for part in [0, 1] {
        let unread = unlisted(Err(Some(libc::ENOTSUP)), Err(Some(libc::ENOTSUP)));
        let (mut top, mut config) = (top, config);
        if part == 0 {
            top.listed = unread;
        } else {
            config.listed = unread;
        }
        assert!(!allowed(top, &[config], USER), "{part}");
    }
}

#[test]
fn a_linked_target_is_judged_by_its_route_and_by_its_resolved_lineage() {
    let layout = Layout::new("place-linked");
    fs::remove_dir_all(layout.at("top/target")).expect("the build directory is removed");
    for (name, mode) in [
        ("volume", 0o755),
        ("volume/target", 0o755),
        ("volume/target/tools", 0o755),
        ("volume/target/pre-push.d", 0o700),
    ] {
        layout.directory(name, mode);
    }
    symlink(layout.at("volume/target"), layout.at("top/target")).expect("the link is made");
    let place = layout.place();
    assert_eq!(
        place.lineage().next(),
        Some(layout.at("volume/target/pre-push.d").as_path())
    );
    assert!(!place.nested());
    assert_eq!(layout.faults(), []);
    layout.mode("volume", 0o775);
    assert_eq!(layout.faults(), named("volume", Fault::Foreign));
    layout.mode("volume", 0o755);
    layout.mode("top", 0o777);
    assert_eq!(layout.faults(), named("top", Fault::Others));
    layout.mode("top", 0o775);
    layout.mode("volume/target", 0o775);
    assert_eq!(layout.faults(), named("volume/target", Fault::Foreign));
    layout.mode("volume/target", 0o755);
    layout.file("volume/rust-toolchain.toml", 0o664);
    assert_eq!(
        layout.faults(),
        named("volume/rust-toolchain.toml", Fault::Foreign)
    );
}

#[test]
fn a_build_directory_linked_out_of_the_checkout_is_judged_by_the_rule_for_a_directory_outside() {
    let layout = Layout::new("place-build");
    fs::remove_dir(layout.at("top/target/tools")).expect("the build directory is removed");
    layout.directory("volume", 0o755);
    layout.directory("volume/build", 0o755);
    symlink(layout.at("volume/build"), layout.at("top/target/tools")).expect("the link is made");
    assert_eq!(layout.place().build(), layout.at("volume/build"));
    assert_eq!(layout.faults(), []);
    layout.mode("volume/build", 0o775);
    assert_eq!(layout.faults(), named("volume/build", Fault::Foreign));
    layout.mode("volume/build", 0o755);
    layout.mode("top/target", 0o775);
    assert_eq!(layout.faults(), named("top/target", Fault::Wider));
}

#[test]
fn a_worktree_whose_parent_resolves_into_the_build_directory_is_nested() {
    let layout = Layout::new("place-nested");
    assert!(!layout.place().nested());
    fs::remove_dir(layout.at("top/target/tools")).expect("the build directory is removed");
    symlink(".", layout.at("top/target/tools")).expect("the link is made");
    let place = layout.place();
    assert_eq!(place.build(), layout.at("top/target"));
    assert!(place.nested());
}

#[test]
fn the_sentence_names_each_path_with_its_fault_and_its_remedy() {
    let top = Path::new("/work");
    assert_eq!(sentence(top, &[]), None);
    let one = |path: &str, fault| sentence(top, &[(PathBuf::from(path), fault)]);
    assert_eq!(
        one("/home", Fault::Foreign).as_deref(),
        Some(
            "another user owns or can write /home, and so can configure Cargo or rustup in the \
             tip's worktree or replace its build; clear the group and other write bits of each \
             named path that you own, or push from a checkout below directories that only you \
             can write"
        )
    );
    assert_eq!(
        one("/work/target", Fault::Owned).as_deref(),
        Some(
            "another user, root included, owns /work/target, each the checkout's top /work or a \
             directory below it; push from a checkout whose top and target directories are your \
             own"
        )
    );
    assert_eq!(
        one("/work", Fault::Others).as_deref(),
        Some("every user can write the checkout's top /work; clear its write bit for other users")
    );
    assert_eq!(
        one("/work/target", Fault::Grouped).as_deref(),
        Some(
            "another group than that of the checkout's top /work holds /work/target; give each \
             named path the top's group"
        )
    );
    let both = sentence(
        top,
        &[
            (PathBuf::from("/work/target"), Fault::Wider),
            (PathBuf::from("/home"), Fault::Foreign),
            (PathBuf::from("/work/target/tools"), Fault::Wider),
        ],
    )
    .expect("the faults have a sentence");
    assert!(
        both.starts_with("another user owns or can write /home, and so"),
        "{both}"
    );
    assert!(
        both.ends_with(
            "; also, its group or other users can write /work/target, /work/target/tools, and \
             the checkout's top /work gives them no such access; clear the write bits that the \
             top lacks from each named path"
        ),
        "{both}"
    );
}

#[test]
fn a_path_passes_the_list_check_only_where_the_read_found_no_list() {
    assert_eq!(screened(Some(false)), None);
    assert_eq!(screened(Some(true)), Some(Fault::Listed));
    assert_eq!(screened(None), Some(Fault::Listed));
    let named = sentence(
        Path::new("/work"),
        &[(PathBuf::from("/work/.cargo/config.toml"), Fault::Listed)],
    );
    assert_eq!(
        named.as_deref(),
        Some(
            "an access control list stands on /work/.cargo/config.toml, or its read failed, and \
             a list can give another user write access that the mode does not show; remove the \
             list from each named path with chmod -N"
        )
    );
}

#[test]
fn a_directory_that_reads_as_owned_by_0_is_root_s_only_where_the_initial_root_reads_as_0() {
    let above = fs::metadata("/").expect("the root directory reads");
    if above.uid() != 0 || above.mode() & SHARED != 0 {
        eprintln!(
            "skipped: the case needs a root directory that reads as owned by 0 and that its group \
             and other users cannot write"
        );
        return;
    }
    let me = match real_uid() {
        0 => 1000,
        me => me,
    };
    let layout = Layout::new("place-remapped");
    let place = layout.place();
    let named = |reading: Reading| {
        place
            .faults(me, reading)
            .expect("the layout reads")
            .contains(&(PathBuf::from("/"), Fault::Foreign))
    };
    let names_root = |mapping: Mapping| named(read_as(mapping));
    let apart = |ids: [u32; 2]| if ids[0] == me { ids[1] } else { ids[0] };
    let (account, overflow) = (apart([4242, 4243]), apart([65_534, 65_533]));
    let remapped = mapping(
        &format!("{overflow}\n"),
        Some(&format!("0 {account} 1\n{me} {me} 1\n")),
        overflow,
        me,
    );
    assert_eq!(
        remapped,
        Mapping::Partial {
            overflow,
            root: Root::Overflow
        }
    );
    assert!(
        names_root(remapped),
        "a 0 that the map gives to another account of the host is no root"
    );
    let verified = Mapping::Partial {
        overflow,
        root: Root::Zero,
    };
    assert!(!names_root(verified));
    assert!(!names_root(Mapping::Whole));
    let here = host_reading();
    let verified = match here.mapping {
        Mapping::Whole | Mapping::Covering => true,
        Mapping::Partial { root, .. } => root == Root::Zero,
        Mapping::Unread => !cfg!(target_os = "linux") || here.root == Some(0),
        Mapping::Unverified | Mapping::Indistinct { .. } => false,
    };
    assert_eq!(
        named(here),
        !verified,
        "this host's own reading, {here:?}, passes its root directory where it verifies root as 0"
    );
    let unmapped = Mapping::Partial {
        overflow: 0,
        root: Root::Overflow,
    };
    assert!(
        names_root(unmapped),
        "the row passes no owner that reads as the overflow id"
    );
    let unread = |root: Option<u32>| Reading {
        mapping: Mapping::Unread,
        root,
        group: Some(OVERFLOW_GROUP),
    };
    assert!(
        !named(unread(Some(0))),
        "under a map that cannot be read, the overflow file's owner that reads as 0 verifies root"
    );
    for root in [Some(overflow), None] {
        assert_eq!(
            named(unread(root)),
            cfg!(target_os = "linux"),
            "under a map that cannot be read, an owner of 0 is root's only beside an overflow \
             file whose owner reads as 0: {root:?}"
        );
    }
}
