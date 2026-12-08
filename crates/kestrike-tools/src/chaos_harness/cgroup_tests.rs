use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use super::*;
use crate::chaos_harness::tests::alone;
use crate::paths::tests::Scratch;

/// A directory tree in a scratch directory that stands in for a delegated cgroup root: each group
/// is a directory with a `cgroup.procs` that lists `count` ids and an empty `cgroup.kill`.
struct Tree(Scratch);

impl Tree {
    fn new() -> Self {
        let tree = Self(Scratch::new("chaos-harness-cgroup"));
        tree.group("root", 0);
        tree
    }

    fn path(&self, below: &str) -> PathBuf {
        self.0.0.join(below)
    }

    fn group(&self, below: &str, count: usize) {
        fs::create_dir(self.path(below)).expect("the group is new");
        let ids: String = (0..count).map(|id| format!("{}\n", 4000 + id)).collect();
        fs::write(self.path(below).join("cgroup.procs"), ids).expect("the group's procs");
        fs::write(self.path(below).join("cgroup.kill"), b"").expect("the group's kill file");
    }

    fn root(&self) -> Result<Root, Text> {
        let handle = File::open(self.path("root")).expect("the root opens");
        Root::admitted(handle, self.path("root"))
    }

    fn killed(&self, below: &str) -> bool {
        fs::read(self.path(below).join("cgroup.kill")).expect("the group's kill file") == b"1"
    }

    fn inode(&self, below: &str) -> u64 {
        fs::metadata(self.path(below)).expect("the group").ino()
    }
}

fn refusal(result: Result<Root, Text>) -> String {
    result.err().expect("the root is refused").to_string()
}

#[test]
fn on_cgroup2_holds_for_a_cgroup_v2_mount_and_for_no_scratch_directory() {
    let tree = Tree::new();
    assert!(!on_cgroup2(
        &File::open(tree.path("root")).expect("the directory")
    ));
    let unified = Path::new("/sys/fs/cgroup");
    if unified.join("cgroup.controllers").exists() {
        assert!(on_cgroup2(&File::open(unified).expect("the cgroup mount")));
    }
}

#[test]
fn open_refuses_an_empty_name_a_link_and_a_directory_outside_cgroup_v2() {
    let tree = Tree::new();
    let link = "--cgroup-root or CAMPAIGN_CGROUP_ROOT names the delegated cgroup root, and no link \
                to it";
    assert_eq!(refusal(Root::open(OsStr::new(""))), link);
    symlink(tree.path("root"), tree.path("link")).expect("the link");
    assert_eq!(refusal(Root::open(tree.path("link").as_os_str())), link);
    let slashed = format!("{}//", tree.path("link").display());
    assert_eq!(refusal(Root::open(OsStr::new(&slashed))), link);
    let root = tree.path("root");
    assert_eq!(
        refusal(Root::open(root.as_os_str())),
        format!(
            "{} is no directory of the cgroup v2 file system: --cgroup-root names a delegated cgroup",
            root.display()
        )
    );
    let absent = tree.path("absent");
    let refused = refusal(Root::open(absent.as_os_str()));
    let head = format!("cannot open the cgroup root {}: ", absent.display());
    assert!(refused.starts_with(&head), "{refused}");
    let file = tree.path("root/cgroup.procs");
    let refused = refusal(Root::open(file.as_os_str()));
    assert!(
        refused.starts_with("cannot open the cgroup root "),
        "{refused}"
    );
}

#[test]
fn a_root_is_admitted_with_the_two_reserved_groups_and_an_earlier_sweeps_worker_groups() {
    let tree = Tree::new();
    assert_eq!(
        tree.root().expect("an empty root").path(),
        tree.path("root")
    );
    tree.group("root/sweep", 0);
    tree.group("root/controller", 0);
    tree.group("root/sweep/controller", 0);
    tree.group("root/sweep/pen-1", 3);
    tree.group("root/sweep/pen-1/inner", 0);
    let root = tree
        .root()
        .expect("a worker group an earlier sweep left may list processes");
    let pens = root.pens().expect("the worker groups");
    let expected = BTreeMap::from([(Text::from("pen-1"), tree.inode("root/sweep/pen-1"))]);
    assert_eq!(pens, expected);
    assert!(
        !tree.killed("root/sweep/pen-1"),
        "admitting a root kills nothing"
    );
    fs::write(tree.path("root/sweep/pen-1/inner/cgroup.procs"), b"7\n8\n").expect("the procs");
    let refused = refusal(tree.root());
    let nested = " holds a process before the run: 2 listed";
    assert!(refused.contains(nested), "{refused}");
}

#[test]
fn a_root_is_refused_for_each_rule_it_breaks() {
    let path = |tree: &Tree| tree.path("root").display().to_string();
    let tree = Tree::new();
    fs::remove_file(tree.path("root/cgroup.procs")).expect("the root's procs");
    assert_eq!(
        refusal(tree.root()),
        format!(
            "{} holds no cgroup.procs: --cgroup-root names a delegated cgroup",
            path(&tree)
        )
    );
    symlink("cgroup.kill", tree.path("root/cgroup.procs")).expect("the link");
    let refused = refusal(tree.root());
    let head = format!(
        "cannot read the cgroup root {}: cannot read cgroup.procs: ",
        path(&tree)
    );
    assert!(refused.starts_with(&head), "{refused}");

    let tree = Tree::new();
    tree.group("root/sweep", 0);
    tree.group("root/other", 0);
    tree.group("root/another", 0);
    assert_eq!(
        refusal(tree.root()),
        format!(
            "the cgroup root {} holds the group 'another', which no sweep of this harness made; a \
             confirm of a later run refuses a group it has no record of",
            path(&tree)
        )
    );

    for (holder, count) in [
        ("root/controller", 1),
        ("root/sweep", 2),
        ("root/sweep/controller", 3),
        ("root/sweep/sweep", 4),
    ] {
        let tree = Tree::new();
        for group in [
            "root/sweep",
            "root/controller",
            "root/sweep/controller",
            "root/sweep/sweep",
        ] {
            tree.group(group, if group == holder { count } else { 0 });
        }
        assert_eq!(
            refusal(tree.root()),
            format!(
                "a group under the cgroup root {} holds a process before the run: {count} listed in \
                 the cgroup.procs files under it, outside the worker groups of an earlier sweep; a \
                 run takes a root of its own",
                path(&tree)
            ),
            "{holder}"
        );
    }

    let tree = Tree::new();
    tree.group("root/controller", 0);
    fs::remove_file(tree.path("root/controller/cgroup.procs")).expect("the group's procs");
    assert_eq!(
        refusal(tree.root()),
        format!(
            "cannot read the groups under the cgroup root {}: the group controller stands and holds \
             no cgroup.procs",
            path(&tree)
        )
    );
}

#[test]
fn restore_counts_and_kills_the_worker_groups_the_sweep_made_and_leaves_every_other_group() {
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    tree.group("root/sweep/controller", 0);
    tree.group("root/sweep/earlier", 5);
    let root = tree.root().expect("the root");
    let before = root.pens().expect("the worker groups before the sweep");
    tree.group("root/sweep/pen-1", 2);
    tree.group("root/sweep/pen-1/inner", 1);
    tree.group("root/sweep/pen-2", 4);
    tree.group("root/sweep/sweep", 0);
    let mut counted = BTreeSet::new();
    assert_eq!(root.restore(&before, &mut counted), Ok(Some(7)));
    for made in [
        "root/sweep/pen-1",
        "root/sweep/pen-1/inner",
        "root/sweep/pen-2",
    ] {
        assert!(tree.killed(made), "{made} got cgroup.kill");
        assert!(counted.contains(&tree.inode(made)), "{made} is counted");
    }
    for left in [
        "root",
        "root/sweep",
        "root/sweep/controller",
        "root/sweep/earlier",
        "root/sweep/sweep",
    ] {
        assert!(!tree.killed(left), "{left} got no cgroup.kill");
        assert!(
            !counted.contains(&tree.inode(left)),
            "{left} stays uncounted"
        );
    }
    assert_eq!(
        root.elsewhere(&counted),
        Ok(5),
        "the earlier sweep's group is counted elsewhere"
    );
    assert!(
        !tree.killed("root/sweep/earlier") && !tree.killed("root/sweep/controller"),
        "the count of the other groups kills none"
    );
}

#[test]
fn restore_takes_a_group_of_an_earlier_name_under_a_new_inode_as_the_sweeps_own() {
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    tree.group("root/sweep/pen-1", 0);
    let root = tree.root().expect("the root");
    let before = root.pens().expect("the worker groups before the sweep");
    fs::rename(tree.path("root/sweep/pen-1"), tree.path("earlier")).expect("the earlier group");
    tree.group("root/sweep/other", 0);
    tree.group("root/sweep/pen-1", 3);
    assert_ne!(
        before.get(&Text::from("pen-1")),
        Some(&tree.inode("root/sweep/pen-1"))
    );
    assert_eq!(root.restore(&before, &mut BTreeSet::new()), Ok(Some(3)));
    assert!(tree.killed("root/sweep/pen-1"));
}

#[test]
fn restore_counts_nothing_without_a_sweep_group_and_leaves_the_groups_under_a_held_lock() {
    let name =
        "restore_counts_nothing_without_a_sweep_group_and_leaves_the_groups_under_a_held_lock";
    if !alone(module_path!(), name) {
        return;
    }
    let tree = Tree::new();
    let root = tree.root().expect("the root");
    assert_eq!(
        root.restore(&BTreeMap::new(), &mut BTreeSet::new()),
        Ok(Some(0))
    );
    tree.group("root/sweep", 0);
    tree.group("root/sweep/pen-1", 2);
    let holder = File::open(tree.path("root/sweep")).expect("the sweep group");
    holder.lock().expect("the lock a sweep holds");
    let mut counted = BTreeSet::new();
    assert_eq!(root.restore(&BTreeMap::new(), &mut counted), Ok(None));
    assert!(!tree.killed("root/sweep/pen-1") && counted.is_empty());
    drop(holder);
    assert_eq!(root.restore(&BTreeMap::new(), &mut counted), Ok(Some(2)));
    let again = File::open(tree.path("root/sweep")).expect("the sweep group");
    again
        .try_lock()
        .expect("restore released the lock at its return");
}

#[test]
fn restore_kills_every_group_it_opened_behind_a_count_it_cannot_make() {
    let name = "restore_kills_every_group_it_opened_behind_a_count_it_cannot_make";
    if !alone(module_path!(), name) {
        return;
    }
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    let root = tree.root().expect("the root");
    tree.group("root/sweep/pen-1", 2);
    tree.group("root/sweep/pen-2", 2);
    fs::remove_file(tree.path("root/sweep/pen-1/cgroup.procs")).expect("the group's procs");
    let refused = root.restore(&BTreeMap::new(), &mut BTreeSet::new());
    let words = refused
        .expect_err("a standing group without procs")
        .to_string();
    assert_eq!(words, "the group pen-1 stands and holds no cgroup.procs");
    assert!(tree.killed("root/sweep/pen-1") && tree.killed("root/sweep/pen-2"));
    fs::remove_file(tree.path("root/sweep/pen-1/cgroup.kill")).expect("the kill file");
    fs::write(tree.path("root/sweep/pen-2/cgroup.kill"), b"").expect("the kill file");
    fs::write(tree.path("root/sweep/pen-1/cgroup.procs"), b"").expect("the group's procs");
    fs::remove_file(tree.path("root/sweep/pen-2/cgroup.procs")).expect("the group's procs");
    symlink("cgroup.kill", tree.path("root/sweep/pen-2/cgroup.procs")).expect("a link as procs");
    let refused = root.restore(&BTreeMap::new(), &mut BTreeSet::new());
    let words = refused.expect_err("a count of a link fails").to_string();
    let head = "cannot read the cgroup.procs of pen-2: cannot read cgroup.procs: ";
    assert!(words.starts_with(head), "{words}");
    assert!(
        tree.killed("root/sweep/pen-2"),
        "a group without a kill file stops no later kill"
    );
}

#[test]
fn a_group_the_walk_cannot_open_is_its_error_behind_the_kill_of_the_others() {
    let name = "a_group_the_walk_cannot_open_is_its_error_behind_the_kill_of_the_others";
    if !alone(module_path!(), name) {
        return;
    }
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    let root = tree.root().expect("the root");
    tree.group("root/sweep/pen-1", 2);
    tree.group("root/sweep/pen-2", 3);
    let closed = fs::Permissions::from_mode(0o000);
    fs::set_permissions(tree.path("root/sweep/pen-1"), closed).expect("the mode");
    if File::open(tree.path("root/sweep/pen-1")).is_ok() {
        return;
    }
    let mut counted = BTreeSet::new();
    let refused = root.restore(&BTreeMap::new(), &mut counted);
    let words = refused
        .expect_err("a group that cannot be opened")
        .to_string();
    assert!(
        words.starts_with("cannot open the group pen-1: "),
        "{words}"
    );
    assert!(
        tree.killed("root/sweep/pen-2"),
        "the group the walk opened is killed"
    );
    assert_eq!(counted.len(), 1);
    fs::set_permissions(
        tree.path("root/sweep/pen-1"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("the mode");
}

/// `soft_descriptors` sets the soft limit on open descriptors to `soft`, or to the hard limit where
/// `soft` is past it, and returns the soft limit it replaced and the one it set.
fn soft_descriptors(soft: libc::rlim_t) -> (libc::rlim_t, libc::rlim_t) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which refers to a live local.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) };
    assert_eq!(read, 0, "the descriptor limit");
    let replaced = limit.rlim_cur;
    limit.rlim_cur = soft.min(limit.rlim_max);
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, which refers to a live local.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) };
    assert_eq!(set, 0, "the descriptor limit");
    (replaced, limit.rlim_cur)
}

#[test]
fn a_walk_that_fills_the_descriptor_table_counts_and_kills_every_group_it_opened() {
    let name = "a_walk_that_fills_the_descriptor_table_counts_and_kills_every_group_it_opened";
    if !alone(module_path!(), name) {
        return;
    }
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    let pens: Vec<String> = (10..50)
        .map(|pen| format!("root/sweep/pen-{pen}"))
        .collect();
    for pen in &pens {
        tree.group(pen, 1);
    }
    let root = tree.root().expect("the root");
    let open = fs::read_dir("/proc/self/fd")
        .expect("the descriptors")
        .count();
    let table = libc::rlim_t::try_from(open + 10).expect("a count of descriptors");
    let (replaced, _) = soft_descriptors(table);
    let mut counted = BTreeSet::new();
    let refused = root.restore(&BTreeMap::new(), &mut counted);
    soft_descriptors(replaced);
    let words = refused.expect_err("a walk past the table").to_string();
    let unlisted = words.strip_prefix("cannot list the group ");
    let unlisted =
        unlisted.and_then(|rest| rest.strip_suffix(": Too many open files (os error 24)"));
    let unlisted = unlisted.unwrap_or_else(|| panic!("the first error is a listing's: {words}"));
    let last = format!("root/sweep/{unlisted}");
    assert!(
        counted.contains(&tree.inode(&last)) && tree.killed(&last),
        "{unlisted}: the group the full table left unlisted is counted and killed"
    );
    assert!(
        counted.len() > 1 && counted.len() < pens.len(),
        "the table ends the walk between its first and its last group: {}",
        counted.len()
    );
    for pen in &pens {
        assert_eq!(
            tree.killed(pen),
            counted.contains(&tree.inode(pen)),
            "{pen}: a group the walk opened is killed with the table full"
        );
    }
}

#[test]
fn a_walk_ends_a_branch_at_its_depth_bound_with_an_error_and_kills_the_group_at_the_bound() {
    let name =
        "a_walk_ends_a_branch_at_its_depth_bound_with_an_error_and_kills_the_group_at_the_bound";
    if !alone(module_path!(), name) {
        return;
    }
    let (_, table) = soft_descriptors(libc::rlim_t::MAX);
    let needed = libc::rlim_t::try_from(DEPTH + 64).expect("a count of descriptors");
    assert!(
        table >= needed,
        "the walk holds a descriptor for each group down to its bound: the hard limit {table} is \
         under {needed}"
    );
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    let root = tree.root().expect("the root");
    let mut below = String::from("root/sweep/pen-1");
    tree.group(&below, 1);
    for _ in 0..=DEPTH {
        below.push_str("/g");
        tree.group(&below, 1);
    }
    let mut counted = BTreeSet::new();
    let refused = root.restore(&BTreeMap::new(), &mut counted);
    let words = refused.expect_err("a nest past the bound").to_string();
    assert_eq!(words, "the group g nests deeper than 256 groups");
    assert_eq!(
        counted.len(),
        DEPTH + 1,
        "the walk opens the groups down to its bound"
    );
    assert!(
        !tree.killed(&below),
        "the group below the bound is not opened"
    );
    let bound = below.strip_suffix("/g").expect("the group at the bound");
    assert!(tree.killed(bound) && tree.killed("root/sweep/pen-1"));
    fs::remove_dir_all(tree.path(&below)).expect("the group below the bound");
    let whole = root.restore(&BTreeMap::new(), &mut BTreeSet::new());
    assert_eq!(
        whole,
        Ok(Some(257)),
        "a leaf at the bound ends a whole walk"
    );
}

#[test]
fn a_mount_table_names_a_cgroup_v2_mount_by_its_device_and_its_type() {
    let table = b"31 26 0:27 / /sys/fs/cgroup rw,nosuid - cgroup2 cgroup2 rw,nsdelegate\n\
                  32 26 0:28 / /sys/fs/pstore rw - pstore pstore rw\n\
                  40 26 0:40 / /mnt/a\\040-\\040cgroup2 rw shared:1 - tmpfs tmpfs rw\n\
                  41 26 0:41 / /old rw - cgroup cgroup rw,cpu\n";
    assert!(mounted(table, "0:27"));
    for other in ["0:28", "0:40", "0:41", "0:2", "26", ""] {
        assert!(!mounted(table, other), "{other}");
    }
    assert!(!mounted(b"31 26 0:27 / /sys/fs/cgroup rw - cgroup2", "31"));
    assert!(mounted(b"31 26 0:27 / /sys/fs/cgroup rw - cgroup2", "0:27"));
}

#[test]
fn the_roots_own_processes_stand_outside_the_count() {
    let tree = Tree::new();
    fs::write(tree.path("root/cgroup.procs"), b"1\n2\n").expect("the root's procs");
    let root = tree
        .root()
        .expect("a root that lists processes of its own is admitted");
    assert_eq!(root.elsewhere(&BTreeSet::new()), Ok(0));
}

#[test]
fn attempts_left_counts_and_kills_each_group_made_directly_under_the_root() {
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    tree.group("root/controller", 0);
    let root = tree.root().expect("the root");
    let mut counted = BTreeSet::new();
    assert_eq!(root.attempts_left(&mut counted), Ok(0));
    tree.group("root/attempt-1", 1);
    tree.group("root/attempt-1/child", 2);
    tree.group("root/attempt-2", 0);
    tree.group("root/sweep/pen-9", 6);
    assert_eq!(root.attempts_left(&mut counted), Ok(3));
    for made in ["root/attempt-1", "root/attempt-1/child", "root/attempt-2"] {
        assert!(
            tree.killed(made) && counted.contains(&tree.inode(made)),
            "{made}"
        );
    }
    for left in ["root/sweep", "root/controller", "root/sweep/pen-9"] {
        assert!(
            !tree.killed(left) && !counted.contains(&tree.inode(left)),
            "{left}"
        );
    }
    assert_eq!(root.elsewhere(&counted), Ok(6));
    assert_eq!(
        root.elsewhere(&BTreeSet::new()),
        Ok(9),
        "every group is counted once"
    );
}

#[test]
fn a_group_that_left_its_parent_counts_as_zero_and_a_link_is_no_group() {
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    let root = tree.root().expect("the root");
    tree.group("root/outside", 9);
    fs::rename(tree.path("root/outside"), tree.path("outside")).expect("the group moves out");
    symlink(tree.path("outside"), tree.path("root/sweep/linked")).expect("a link to a group");
    let mut counted = BTreeSet::new();
    assert_eq!(root.restore(&BTreeMap::new(), &mut counted), Ok(Some(0)));
    assert!(
        !tree.killed("outside") && counted.is_empty(),
        "a link is followed to no group"
    );
    tree.group("root/sweep/pen-1", 4);
    let pen = Rc::new(File::open(tree.path("root/sweep/pen-1")).expect("the group"));
    let base = Rc::new(File::open(tree.path("root/sweep")).expect("the sweep group"));
    let group = Group {
        handle: Rc::clone(&pen),
        name: Text::from("pen-1"),
        parent: base,
        inode: tree.inode("root/sweep/pen-1"),
    };
    assert_eq!(processes_in(&group), Ok(4));
    fs::remove_file(tree.path("root/sweep/pen-1/cgroup.procs")).expect("the group's procs");
    fs::rename(tree.path("root/sweep/pen-1"), tree.path("gone")).expect("the group leaves");
    assert_eq!(
        processes_in(&group),
        Ok(0),
        "a group that went away lists nothing"
    );
    tree.group("root/sweep/pen-1", 1);
    assert_eq!(processes_in(&group), Ok(0), "another group took the name");
}

#[test]
fn elsewhere_refuses_a_root_that_lost_its_procs() {
    let tree = Tree::new();
    let root = tree.root().expect("the root");
    fs::remove_file(tree.path("root/cgroup.procs")).expect("the root's procs");
    let refused = root
        .elsewhere(&BTreeSet::new())
        .expect_err("no cgroup.procs");
    assert_eq!(
        refused.to_string(),
        "the cgroup root holds no cgroup.procs at the run's end"
    );
}

#[test]
fn a_count_reads_ids_between_any_ascii_white_space() {
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    let root = tree.root().expect("the root");
    tree.group("root/sweep/pen-1", 0);
    fs::write(
        tree.path("root/sweep/pen-1/cgroup.procs"),
        b"1 2\t3\n\n4\x0b5\x0c6\r7",
    )
    .expect("procs");
    assert_eq!(
        root.restore(&BTreeMap::new(), &mut BTreeSet::new()),
        Ok(Some(7))
    );
}

#[test]
fn a_count_refuses_a_procs_file_past_its_bound_and_kills_the_group() {
    let name = "a_count_refuses_a_procs_file_past_its_bound_and_kills_the_group";
    if !alone(module_path!(), name) {
        return;
    }
    let tree = Tree::new();
    tree.group("root/sweep", 0);
    let root = tree.root().expect("the root");
    tree.group("root/sweep/pen-1", 0);
    let most = usize::try_from(PROCS_BYTES).expect("the bound");
    let procs = tree.path("root/sweep/pen-1/cgroup.procs");
    fs::write(&procs, "7\n".repeat(most / 2)).expect("procs at the bound");
    let counted = root.restore(&BTreeMap::new(), &mut BTreeSet::new());
    assert_eq!(
        counted,
        Ok(Some(1 << 23)),
        "a file of the bound is counted whole"
    );
    fs::write(&procs, "7\n".repeat(most / 2) + "8").expect("procs past the bound");
    fs::write(tree.path("root/sweep/pen-1/cgroup.kill"), b"").expect("the kill file");
    let refused = root.restore(&BTreeMap::new(), &mut BTreeSet::new());
    let words = refused.expect_err("a file past the bound").to_string();
    let rule = "cannot read the cgroup.procs of pen-1: it holds more than 16777216 bytes";
    assert_eq!(words, rule);
    assert!(tree.killed("root/sweep/pen-1"));
}
