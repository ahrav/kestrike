//! A host of made files on which a block of the reconciler guide runs, and what a stop of that host leaves.
//!
//! [`Site::run`] runs a block in `bash` with each absolute path of it below a scratch directory. A directory
//! ahead of `PATH` holds a program for each act that changes a file or asks the service manager ([`ACT`]): it
//! keeps the tree as it stands and then makes the act, or stands in for the manager, `sudo` and the clock.
//!
//! LOSS: a [`Disk`] holds what the syncs of the blocks have written out. A loss of power keeps any part of the
//! rest, and [`Disk::left`] gives each subset: every name that changed since its directory's last sync as it was
//! or as it is, and every file with unsynced content whole, or as its last sync left it, or empty. A journal of
//! metadata loses less, so a moment that is whole here is whole there.
//!
//! The two builds are stand-ins ([`build`]) that load a file of their own format and refuse the other's in the
//! builds' own words.

use std::collections::BTreeSet;
use std::io::Write;

use super::*;

/// The roots of the absolute paths in a block, each of which a case places below its scratch directory.
const ROOTS: [&str; 2] = ["/usr/local/", "/etc/"];

/// The unit file's own path.
const UNIT_FILE: &str = "/etc/systemd/system/kestrike-reconciler.service";

/// The link by which a boot starts the unit: `enable` makes it, and `disable` removes it.
const WANTED: &str = "/etc/systemd/system/multi-user.target.wants/kestrike-reconciler.service";

/// The program that stands ahead of each act's own one on `PATH`. It numbers the acts of a run, keeps the tree
/// and the unit file that the manager has loaded ahead of each one, with a second link to each inode so that no
/// later file takes its number, and ends the block at the act that `CUT` numbers. `install` is shown in its
/// three steps over a file that stands: the name removed, a file made, and the copy.
const ACT: &str = r#"#!/bin/bash
name=${0##*/}
PATH=/usr/bin:/bin
seen() {
  n=$(( $(cat "$WALK/count") + 1 ))
  echo "$n" > "$WALK/count"
  find "$TOP/host" -mindepth 1 -printf '%P\t%y\t%i\t%l\n' > "$WALK/$n.tree"
  cp -a -- "$TOP/host" "$WALK/$n.files"
  cp -al -- "$TOP/host" "$WALK/$n.inodes"
  cp -- "$TOP/loaded" "$WALK/$n.loaded"
  printf '%s\n' "$@" > "$WALK/$n.act"
  [ "$n" -ne "$CUT" ] || exit 97
}
start() {
  read -r executable _ _ config < <(sed -n 's/^ExecStart=//p' "$TOP/loaded")
  bash "$executable" run --config "$config" 2>&1 | tee -a "$WALK/starts" > "$TOP/running"
}
wanted=$TOP/host/etc/systemd/system/multi-user.target.wants/kestrike-reconciler.service
seen "$name" "$@"
case $name in
  install)
    if [ -f "${!#}" ]; then
      rm -- "${!#}"; seen install removed
      : > "${!#}"; seen install made
    fi
    exec install "$@" ;;
  sudo) shift 2; exec bash "$@" ;;
  sleep | ended) exit 0 ;;
  date) echo "$(( $(date -u +%s) + 3 ))" ;;
  systemctl)
    case $1 in
      daemon-reload) cp -- "$TOP/host/etc/systemd/system/kestrike-reconciler.service" "$TOP/loaded" ;;
      show) sed -n 's/^ExecStart=\([^ ]*\)\(.*\)/ExecStart={ path=\1 ; argv[]=\1\2 ; }/p' "$TOP/loaded" ;;
      start) [ -s "$TOP/running" ] || start ;;
      restart) start ;;
      stop) : > "$TOP/running" ;;
      enable) ln -s -- "$TOP/host/etc/systemd/system/kestrike-reconciler.service" "$wanted" ;;
      disable) rm -- "$wanted" ;;
      is-enabled) if [ -L "$wanted" ]; then echo enabled; else echo disabled; exit 1; fi ;;
      *) exit 1 ;;
    esac ;;
  *) exec "$name" "$@" ;;
esac
"#;

/// The acts that [`ACT`] stands ahead of, and the one behind a block's last line.
const ACTS: [&str; 11] = [
    "mkdir",
    "cp",
    "install",
    "ln",
    "mv",
    "sync",
    "sudo",
    "sleep",
    "date",
    "systemctl",
    "ended",
];

/// The refusal of a file of format 2 by the former build, as the guide quotes it.
pub(super) const FORMER_REFUSES: &str = "configuration file: format 2, expected 1";

/// The refusal of a file of format 1 by this build.
pub(super) const THIS_REFUSES: &str =
    "configuration file: format 1, expected 2, which states no `replacement`";

/// A stand-in for a build: a `bash` program that loads a file of format `reads`, prints `build <reads>` and the
/// file's `population_cap`, and refuses a file of the format `other` by `line` and every other text by a third.
fn build(reads: u32, other: u32, line: &str) -> String {
    format!(
        r#"#!/bin/bash
format=$(jq -r .format -- "$3" 2> /dev/null)
case $format in
  {reads}) echo "build {reads} cap $(jq -c .population_cap -- "$3")" ;;
  {other}) echo 'kestrike-reconciler: '"$3"': {line}' >&2; exit 2 ;;
  *) echo 'kestrike-reconciler: '"$3"': configuration file: unread' >&2; exit 2 ;;
esac
"#
    )
}

/// What stands at one name of a tree: its inode's number and a directory, a file's content or a link's text.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    inode: u64,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Directory,
    File(Vec<u8>),
    Link(String),
}

/// A tree by the path of each name below its root.
type Tree = BTreeMap<String, Entry>;

/// The directory that holds `path`, as a path of a [`Tree`].
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// What the syncs so far have written out: the names of each directory as its last sync found them, and the
/// content of each inode as its last sync found it.
#[derive(Debug, Clone)]
struct Disk {
    names: Tree,
    contents: BTreeMap<u64, Vec<u8>>,
}

impl Disk {
    /// A disk that holds all of `tree`.
    fn whole(tree: &Tree) -> Self {
        let content = |entry: &Entry| match &entry.kind {
            Kind::File(content) => Some((entry.inode, content.clone())),
            _ => None,
        };
        let contents = tree.values().filter_map(content).collect();
        let names = tree.clone();
        Self { names, contents }
    }

    /// Takes the sync of `path`, as `tree` stands behind it: a file's content, or a directory's names.
    fn sync(&mut self, path: &str, tree: &Tree) {
        match tree.get(path) {
            Some(Entry {
                inode,
                kind: Kind::File(content),
            }) => {
                self.contents.insert(*inode, content.clone());
            }
            _ => {
                self.names.retain(|name, _| parent(name) != path);
                let held = tree.iter().filter(|(name, _)| parent(name) == path);
                self.names.extend(held.map(|(n, e)| (n.clone(), e.clone())));
            }
        }
    }

    /// Each tree that a loss of power can leave while `tree` stands: every name that changed since its
    /// directory's last sync as it was or as it is, and every content that changed since its file's last sync
    /// as it was written out, or empty where it never was, or as it is.
    fn left(&self, tree: &Tree) -> Vec<Tree> {
        let name = |entry: Option<&Entry>| {
            entry.map(|entry| match &entry.kind {
                Kind::Link(text) => (entry.inode, text.clone()),
                _ => (entry.inode, String::new()),
            })
        };
        let paths: BTreeSet<&String> = self.names.keys().chain(tree.keys()).collect();
        let changed = |path: &&String| name(self.names.get(*path)) != name(tree.get(*path));
        let names: Vec<&String> = paths.into_iter().filter(changed).collect();
        let unsynced = |entry: &Entry| match &entry.kind {
            Kind::File(content) => {
                (self.contents.get(&entry.inode) != Some(content)).then_some(entry.inode)
            }
            _ => None,
        };
        let inodes: BTreeSet<u64> = tree.values().filter_map(unsynced).collect();
        let open = names.len() + inodes.len();
        assert!(open <= 12, "{open} names and contents stand unsynced");
        let tree_of = |kept: u32| {
            let mut left = self.names.clone();
            left.extend(
                tree.iter()
                    .map(|(path, entry)| (path.clone(), entry.clone())),
            );
            for (bit, path) in names.iter().enumerate() {
                let from = if kept >> bit & 1 == 1 {
                    tree
                } else {
                    &self.names
                };
                match from.get(*path) {
                    Some(entry) => left.insert((*path).clone(), entry.clone()),
                    None => left.remove(*path),
                };
            }
            let lost: BTreeSet<&u64> = (inodes.iter().enumerate())
                .filter(|(at, _)| kept >> (names.len() + at) & 1 == 0)
                .map(|(_, inode)| inode)
                .collect();
            for entry in left.values_mut() {
                if let Kind::File(content) = &mut entry.kind
                    && lost.contains(&entry.inode)
                {
                    *content = self.contents.get(&entry.inode).cloned().unwrap_or_default();
                }
            }
            left
        };
        (0..1 << open).map(tree_of).collect()
    }
}

/// The content of the file that the absolute `path` resolves to in `tree`, whose links' absolute texts open
/// with `root`; none where a name is absent or the walk ends at a directory.
fn resolved<'a>(tree: &'a Tree, root: &str, path: &str) -> Option<&'a [u8]> {
    let mut rest: Vec<String> = path.split('/').rev().map(str::to_owned).collect();
    let mut at = String::new();
    let mut links = 0;
    while let Some(name) = rest.pop() {
        if name.is_empty() {
            continue;
        }
        let next = if at.is_empty() {
            name
        } else {
            format!("{at}/{name}")
        };
        match &tree.get(&next)?.kind {
            Kind::Directory => at = next,
            Kind::File(content) => return rest.is_empty().then_some(content),
            Kind::Link(text) => {
                links += 1;
                assert!(links < 40, "a loop of links at {next}");
                let inner = text.strip_prefix(root);
                if inner.is_some() {
                    at.clear();
                }
                rest.extend(inner.unwrap_or(text).split('/').rev().map(str::to_owned));
            }
        }
    }
    None
}

/// The file a command makes at `to` from `text`. A child writes the file that a case starts, since a fork of
/// another case can hold a descriptor that this process has open for writing.
fn installed(mode: &str, text: &str, to: &Path) {
    let mut child = Command::new("install")
        .args(["-D", "-m", mode, "-T", "--", "/dev/stdin"])
        .arg(to)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(text.as_bytes()).unwrap();
    drop(input);
    assert!(child.wait().unwrap().success(), "{}", to.display());
}

/// The tree that [`ACT`] kept in `walk` as the one ahead of the act `n`.
fn kept(walk: &Path, n: usize) -> Tree {
    let listed = fs::read_to_string(walk.join(format!("{n}.tree"))).unwrap();
    let entry = |line: &str| {
        let fields: Vec<&str> = line.split('\t').collect();
        let [path, kind, inode, link] = fields[..] else {
            panic!("{line}");
        };
        let kind = match kind {
            "d" => Kind::Directory,
            "f" => Kind::File(fs::read(walk.join(format!("{n}.files")).join(path)).unwrap()),
            "l" => Kind::Link(link.to_owned()),
            other => panic!("{other} at {path}"),
        };
        let inode = inode.parse().unwrap();
        (path.to_owned(), Entry { inode, kind })
    };
    listed.lines().map(entry).collect()
}

/// What a start gives: the line that the build printed behind its load, the words with which it refused its
/// file, or what the start did not find; `Rests` where a boot starts no disabled unit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Start {
    Runs(String),
    Refuses(String),
    Lacks(&'static str),
    Rests,
}

/// One run of a block: each act with its words, the last of them `ended`, the tree and the unit file that the
/// manager has loaded ahead of each, the block's status and output, and each start that the manager made.
pub(super) struct Run {
    pub(super) acts: Vec<Vec<String>>,
    trees: Vec<Tree>,
    loaded: Vec<Vec<u8>>,
    pub(super) status: Option<i32>,
    pub(super) printed: String,
    pub(super) starts: String,
}

/// The starts that one moment of a run can give, each with who makes it.
type Starts = BTreeSet<(&'static str, Start)>;

/// A host below a scratch directory on which the former build runs on a file of format 1, both at the paths that
/// the shipped unit file names.
pub(super) struct Site {
    pub(super) scratch: Scratch,
    disk: Disk,
    pub(super) runs: u32,
    /// What a person answers at a block's question.
    pub(super) reply: &'static str,
    started: RefCell<BTreeMap<[Vec<u8>; 2], Start>>,
}

impl Site {
    pub(super) fn new(label: &str) -> Self {
        let site = Self {
            scratch: Scratch::new(label),
            disk: Disk::whole(&Tree::new()),
            runs: 0,
            reply: "yes",
            started: RefCell::default(),
        };
        let path = |name: &str| site.scratch.path().join(name);
        installed("0755", ACT, &path("stand/act"));
        for name in ACTS {
            std::os::unix::fs::symlink("act", path("stand").join(name)).unwrap();
        }
        let mut former: Value = serde_json::from_str(fixture::CONFIG).unwrap();
        former["format"] = json!(1);
        former["replacement"] = json!({"units": 64});
        let unit = site.placed(include_str!("../../../kestrike-reconciler.service"));
        let former_build = build(1, 2, FORMER_REFUSES);
        let unit_file = format!("host{UNIT_FILE}");
        let files = [
            ("hold", "0600", "a line of an ended hold\n"),
            ("build-2", "0755", &build(2, 1, THIS_REFUSES)),
            ("unit", "0644", &unit),
            ("loaded", "0644", &unit),
            ("running", "0644", "a run of the former pair\n"),
            (
                "host/usr/local/bin/kestrike-reconciler",
                "0755",
                &former_build,
            ),
            (
                "host/etc/kestrike-reconciler/config.json",
                "0644",
                &former.to_string(),
            ),
            (&unit_file, "0644", &unit),
        ];
        for (name, mode, text) in files {
            installed(mode, text, &path(name));
        }
        let wanted = path(&format!("host{WANTED}"));
        fs::create_dir(wanted.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(path(&unit_file), wanted).unwrap();
        site
    }

    pub(super) fn host(&self) -> String {
        format!("{}/host", self.scratch.path().display())
    }

    /// `text` with each absolute path of [`ROOTS`] below the host's directory.
    fn placed(&self, text: &str) -> String {
        ROOTS.iter().fold(text.to_owned(), |text, root| {
            text.replace(root, &format!("{}{root}", self.host()))
        })
    }

    /// The line that the manager's last start printed, or the one of the run that the site began with.
    pub(super) fn running(&self) -> String {
        let line = fs::read_to_string(self.scratch.path().join("running")).unwrap();
        line.trim().to_owned()
    }

    /// Runs `block` with the site's `reply` on its standard input and each placeholder of `values` replaced by its value, where
    /// `@` opens the name of a file of the scratch directory. The run ends ahead of the act that `cut` numbers.
    pub(super) fn run(&mut self, block: &str, values: &[(&str, &str)], cut: Option<usize>) -> Run {
        self.runs += 1;
        let top = self.scratch.path().to_owned();
        let walk = top.join(format!("walk-{}", self.runs));
        fs::create_dir(&walk).unwrap();
        fs::write(walk.join("count"), "0").unwrap();
        fs::write(walk.join("starts"), "").unwrap();
        let mut text = self.placed(block);
        for (name, value) in values {
            assert!(text.contains(name), "the block holds no {name}");
            text = text.replace(name, &value.replace('@', &format!("{}/", top.display())));
        }
        let open = text
            .find('<')
            .filter(|at| text[*at + 1..].starts_with(char::is_alphabetic));
        assert_eq!(
            open.map(|at| &text[at..]),
            None,
            "a placeholder with no value"
        );
        let path = format!("{}:/usr/bin:/bin", top.join("stand").display());
        let mut child = Command::new("bash")
            .args(["-c", &format!("{text}\nstatus=$?; ended; exit $status")])
            .env_clear()
            .envs([("PATH", path.as_str()), ("LC_ALL", "C")])
            .env("TOP", &top)
            .env("WALK", &walk)
            .env("CUT", cut.map_or(0, |act| act + 1).to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A block that ends ahead of its question reads nothing, and the write then meets a closed pipe.
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{}\n", self.reply).as_bytes());
        let output = child.wait_with_output().unwrap();
        let count = fs::read_to_string(walk.join("count")).unwrap();
        let acts = 1..=count.trim().parse::<usize>().unwrap();
        let words = |n: usize| {
            let words = fs::read_to_string(walk.join(format!("{n}.act"))).unwrap();
            words.lines().map(str::to_owned).collect()
        };
        let trees: Vec<Tree> = acts.clone().map(|n| kept(&walk, n)).collect();
        if self.runs == 1 {
            self.disk = Disk::whole(&trees[0]);
        }
        let loaded = |n: usize| fs::read(walk.join(format!("{n}.loaded"))).unwrap();
        Run {
            loaded: acts.clone().map(loaded).collect(),
            acts: acts.map(words).collect(),
            trees,
            status: output.status.code(),
            printed: format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                stderr(&output)
            ),
            starts: fs::read_to_string(walk.join("starts")).unwrap(),
        }
    }

    /// What each moment of `run` can give, with the act that it stands ahead of: a boot and a command by hand
    /// over every tree that a loss of power leaves there, and a start by hand, which goes by the unit file that
    /// the manager has loaded. Behind it the disk stands as the run leaves it.
    pub(super) fn moments(&mut self, run: &Run) -> Vec<(String, Starts)> {
        let host = self.host();
        let mut moments = Vec::new();
        for (at, (act, tree)) in run.acts.iter().zip(&run.trees).enumerate() {
            let mut starts = Starts::from([("a start by hand", self.start(tree, &run.loaded[at]))]);
            for left in self.disk.left(tree) {
                starts.insert(("a boot", self.boot(&left)));
                starts.insert(("a command by hand", self.command(&left)));
            }
            moments.push((act.join(" ").replace(&host, ""), starts));
            if act[0] == "sync" {
                let behind = &run.trees[at + 1];
                for path in act[1..].iter().filter(|word| !word.starts_with('-')) {
                    let path = path.strip_prefix(&host).unwrap().trim_start_matches('/');
                    self.disk.sync(path, behind);
                    // `-f` writes out the file system: what stands below the named directory is a part of it.
                    let below = format!("{path}/");
                    let below = behind.keys().filter(|name| name.starts_with(&below));
                    for name in below.filter(|_| act[1] == "-f") {
                        self.disk.sync(name, behind);
                    }
                }
            }
        }
        moments
    }

    /// Writes out all that `run` left, as the time up to a later order does.
    pub(super) fn settle(&mut self, run: &Run) {
        self.disk = Disk::whole(run.trees.last().unwrap());
    }

    /// What a boot and a command by hand give behind `run`, with nothing lost.
    pub(super) fn behind(&self, run: &Run) -> [Start; 2] {
        let tree = run.trees.last().unwrap();
        [self.boot(tree), self.command(tree)]
    }

    fn boot(&self, tree: &Tree) -> Start {
        if !tree.contains_key(WANTED.trim_start_matches('/')) {
            return Start::Rests;
        }
        match resolved(tree, &self.host(), UNIT_FILE) {
            Some(unit) => self.start(tree, unit),
            None => Start::Lacks("no unit file"),
        }
    }

    /// What a command of a person gives who names both files by the paths of the shipped unit file.
    fn command(&self, tree: &Tree) -> Start {
        self.start(
            tree,
            self.placed(include_str!("../../../kestrike-reconciler.service"))
                .as_bytes(),
        )
    }

    /// What the one command of the text `unit` gives over `tree`: the executable that it names, run over the
    /// file that it names.
    fn start(&self, tree: &Tree, unit: &[u8]) -> Start {
        let root = self.host();
        let at = |path: &str| resolved(tree, &root, path.strip_prefix(&root).unwrap_or(path));
        let unit = String::from_utf8_lossy(unit);
        let Some(command) = unit
            .lines()
            .find_map(|line| line.strip_prefix("ExecStart="))
        else {
            return Start::Lacks("a unit file with no command");
        };
        let words: Vec<&str> = command.split(' ').collect();
        let [executable, "run", "--config", config] = words[..] else {
            panic!("{command}");
        };
        let Some(executable) = at(executable).filter(|text| text.starts_with(b"#!")) else {
            return Start::Lacks("no whole executable");
        };
        let Some(config) = at(config) else {
            return Start::Lacks("no configuration file");
        };
        let pair = [executable.to_vec(), config.to_vec()];
        let mut started = self.started.borrow_mut();
        let first = |pair: &[Vec<u8>; 2]| self.first_start(pair);
        started.entry(pair).or_insert_with_key(first).clone()
    }

    fn first_start(&self, pair: &[Vec<u8>; 2]) -> Start {
        let [executable, config] =
            ["start-executable", "start-config"].map(|name| self.scratch.path().join(name));
        fs::write(&executable, &pair[0]).unwrap();
        fs::write(&config, &pair[1]).unwrap();
        let mut start = Command::new("bash");
        start
            .arg(&executable)
            .args(["run", "--config"])
            .arg(&config);
        let output = start.output().unwrap();
        match output.status.code() {
            Some(0) => Start::Runs(String::from_utf8(output.stdout).unwrap().trim().to_owned()),
            Some(2) => {
                let line = stderr(&output);
                let (_, refusal) = line.trim().rsplit_once("start-config: ").unwrap();
                Start::Refuses(refusal.to_owned())
            }
            _ => panic!("{output:?}"),
        }
    }

    /// Keeps the host and what its manager holds under `name`, or puts them back from there.
    pub(super) fn copy(&self, name: &str, back: bool) {
        let (top, kept) = (self.scratch.path(), self.scratch.path().join(name));
        fs::create_dir_all(&kept).unwrap();
        for held in ["host", "loaded", "running"] {
            let ends = [top.join(held), kept.join(held)];
            let [from, to] = if back {
                [&ends[1], &ends[0]]
            } else {
                [&ends[0], &ends[1]]
            };
            let _ = fs::remove_dir_all(to).or_else(|_| fs::remove_file(to));
            let copied = Command::new("cp")
                .args(["-a", "--"])
                .args([from, to])
                .status()
                .unwrap();
            assert!(copied.success());
        }
    }
}
