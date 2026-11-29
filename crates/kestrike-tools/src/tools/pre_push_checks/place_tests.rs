use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::{Facts, Fault, Place, Stand, directory, entry, sentence};
use crate::ownership::real_uid;
use crate::paths::tests::Scratch;

const USER: u32 = 1000;
const GROUP: u32 = 100;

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
            directory(stand, found, top, USER),
            expected,
            "{stand:?} {found:?} under {top:?}"
        );
    }
    assert_eq!(
        directory(Stand::Outside, facts(0, 0, 0o040_755), top, 0),
        None
    );
}

#[test]
fn an_entry_is_judged_by_the_rule_of_the_directory_that_holds_it() {
    let top = facts(USER, GROUP, 0o040_775);
    let closed = facts(USER, GROUP, 0o040_755);
    let link = facts(USER, GROUP, 0o120_777);
    for (stand, link, target, top, expected) in [
        (
            Stand::Top,
            link,
            facts(USER, GROUP, 0o100_644),
            closed,
            None,
        ),
        (Stand::Top, link, facts(USER, GROUP, 0o100_664), top, None),
        (
            Stand::Top,
            link,
            facts(USER, GROUP, 0o100_664),
            closed,
            Some(Fault::Wider),
        ),
        (
            Stand::Top,
            link,
            facts(USER, GROUP, 0o100_666),
            top,
            Some(Fault::Wider),
        ),
        (
            Stand::Top,
            link,
            facts(USER, 7, 0o100_664),
            top,
            Some(Fault::Grouped),
        ),
        (Stand::Top, link, facts(USER, 7, 0o100_644), top, None),
        (Stand::Below, link, facts(USER, GROUP, 0o040_775), top, None),
        (
            Stand::Own,
            link,
            facts(USER, 7, 0o100_664),
            top,
            Some(Fault::Grouped),
        ),
        (
            Stand::Top,
            link,
            facts(1001, GROUP, 0o100_644),
            top,
            Some(Fault::Owned),
        ),
        (
            Stand::Top,
            link,
            facts(0, GROUP, 0o100_644),
            top,
            Some(Fault::Owned),
        ),
        (
            Stand::Top,
            facts(1001, GROUP, 0o120_777),
            facts(USER, GROUP, 0o100_644),
            top,
            Some(Fault::Owned),
        ),
        (
            Stand::Outside,
            link,
            facts(USER, GROUP, 0o100_644),
            top,
            None,
        ),
        (Stand::Outside, link, facts(USER, 7, 0o100_644), top, None),
        (
            Stand::Outside,
            link,
            facts(USER, GROUP, 0o100_664),
            top,
            Some(Fault::Foreign),
        ),
        (
            Stand::Outside,
            link,
            facts(0, 0, 0o100_644),
            top,
            Some(Fault::Foreign),
        ),
        (
            Stand::Outside,
            facts(0, 0, 0o120_777),
            facts(USER, GROUP, 0o100_644),
            top,
            Some(Fault::Foreign),
        ),
    ] {
        assert_eq!(
            entry(stand, link, target, top, USER),
            expected,
            "{stand:?} {link:?} {target:?} under {top:?}"
        );
    }
}

struct Layout {
    scratch: Scratch,
    top: PathBuf,
}

impl Layout {
    fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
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
        self.place()
            .faults(real_uid())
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
    layout.mode("top", 0o777);
    assert_eq!(layout.faults(), named("top", Fault::Others));
    layout.mode("top", 0o775);
    layout.mode("", 0o770);
    assert_eq!(layout.faults(), named("", Fault::Foreign));
}

#[test]
fn a_cargo_or_rustup_entry_is_judged_in_each_directory_above_the_worktree() {
    let layout = Layout::new("place-entries");
    layout.directory("top/.cargo", 0o755);
    layout.file("top/.cargo/config.toml", 0o644);
    layout.file("top/target/rust-toolchain.toml", 0o644);
    layout.file("top/target/pre-push.d/rust-toolchain", 0o600);
    layout.file("rust-toolchain.toml", 0o644);
    assert_eq!(layout.faults(), []);
    layout.mode("top/.cargo/config.toml", 0o664);
    assert_eq!(
        layout.faults(),
        named("top/.cargo/config.toml", Fault::Wider)
    );
    layout.mode("top", 0o775);
    assert_eq!(layout.faults(), []);
    layout.mode("top/.cargo", 0o777);
    assert_eq!(
        layout.faults(),
        [
            ("top/.cargo".to_owned(), Fault::Wider),
            ("top/.cargo/config.toml".to_owned(), Fault::Wider)
        ]
    );
    layout.mode("top/.cargo", 0o775);
    layout.mode("top/target/pre-push.d/rust-toolchain", 0o666);
    assert_eq!(
        layout.faults(),
        named("top/target/pre-push.d/rust-toolchain", Fault::Wider)
    );
    layout.mode("top/target/pre-push.d/rust-toolchain", 0o600);
    layout.mode("rust-toolchain.toml", 0o664);
    assert_eq!(
        layout.faults(),
        named("rust-toolchain.toml", Fault::Foreign)
    );
    layout.mode("rust-toolchain.toml", 0o644);
    symlink("absent", layout.at("top/rust-toolchain")).expect("the link is made");
    assert_eq!(layout.faults(), named("top/rust-toolchain", Fault::Foreign));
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
            "another user owns /work/target, each the checkout's top /work or an entry below it; \
             push from a checkout whose top, target directories and Cargo and rustup entries are \
             your own"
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
