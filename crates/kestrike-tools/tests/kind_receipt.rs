#![cfg(target_os = "linux")]

use std::fs::{self, Permissions};
use std::io::Read;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::python::hexdigest;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";
const USAGE: &str = "usage: kind-receipt check KIND | kind-receipt lock KIND | kind-receipt listing KIND | kind-receipt seed KIND COMMIT LOCK-SHA256 LISTING-SHA256\n";

/// `made` makes a scratch directory of this suite under the scratch root.
fn made() -> Scratch {
    Scratch::within(scratch_root(), "kind-receipt")
}

fn laid_kind(scratch: &Scratch, lock: &str, listing: &str) -> [String; 2] {
    let kind = scratch.0.join("kind");
    fs::create_dir(&kind).unwrap();
    fs::write(kind.join("start-form.lock"), lock).unwrap();
    fs::write(kind.join("closure.txt"), listing).unwrap();
    [hexdigest(lock.as_bytes()), hexdigest(listing.as_bytes())]
}

fn ran(dir: &Path, umask: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("timeout")
        .args([
            "-k",
            "5",
            "60",
            "/bin/sh",
            "-c",
            "umask \"$1\" && shift && exec \"$@\"",
            "sh",
            umask,
            BINARY,
        ])
        .arg(top)
        .arg("kind-receipt")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("the tool starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn passed() -> (Option<i32>, String, String) {
    (Some(0), String::new(), String::new())
}

fn refused(line: &str) -> (Option<i32>, String, String) {
    (Some(1), String::new(), format!("kind-receipt: {line}\n"))
}

#[test]
fn the_tool_seeds_a_receipt_at_mode_0644_under_each_umask_and_checks_it_by_each_spelling() {
    for umask in ["000", "022", "077"] {
        let scratch = made();
        let [lock, listing] = laid_kind(&scratch, "adapted-lock\n", "a v1\nb v1\n");
        let seeded = ran(
            &scratch.0,
            umask,
            &["seed", "kind", COMMIT, &lock, &listing],
        );
        assert_eq!(seeded, passed(), "the seeding under a umask of {umask}");
        let seed = scratch.0.join("kind.seed");
        assert_eq!(
            fs::read_to_string(&seed).unwrap(),
            format!("seeded {COMMIT}\n{lock}  start-form.lock\n{listing}  closure.txt\n")
        );
        let mode = fs::metadata(&seed).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o644, "the receipt's mode under a umask of {umask}");
        let whole = scratch.0.join("kind");
        for named in ["kind", "./kind", "kind/", whole.to_str().unwrap()] {
            let checked = ran(&scratch.0, umask, &["check", named]);
            assert_eq!(
                checked,
                passed(),
                "the check of {named} under a umask of {umask}"
            );
        }
        symlink("kind", scratch.0.join("kind-link")).unwrap();
        fs::copy(&seed, scratch.0.join("kind-link.seed")).unwrap();
        for named in ["kind-link", "kind-link/"] {
            let checked = ran(&scratch.0, umask, &["check", named]);
            assert_eq!(checked, refused("kind-link is no directory"), "{named}");
        }
    }
}

#[test]
fn each_refusal_is_one_line_on_standard_error_behind_exit_1() {
    let scratch = made();
    let [lock, listing] = laid_kind(&scratch, "adapted-lock\n", "a v1\nb v1\n");
    let seed = ["seed", "kind", COMMIT, lock.as_str(), listing.as_str()];
    assert_eq!(ran(&scratch.0, "022", &seed), passed());
    assert_eq!(
        ran(&scratch.0, "022", &seed),
        refused("kind.seed stands, the receipt of an earlier seeding")
    );
    let check = |row: &str, line: &str| {
        assert_eq!(
            ran(&scratch.0, "022", &["check", "kind"]),
            refused(line),
            "{row}"
        );
    };
    let receipt = scratch.0.join("kind.seed");
    fs::set_permissions(&receipt, Permissions::from_mode(0o664)).unwrap();
    check(
        "a receipt that its group may write",
        "kind.seed has a second name, or its group or others may write it",
    );
    fs::set_permissions(&receipt, Permissions::from_mode(0o644)).unwrap();
    fs::write(scratch.0.join("kind/closure.txt"), "a v1\nc v2\n").unwrap();
    check(
        "the listing replaced",
        "kind.seed is not the receipt of start-form.lock and closure.txt in kind",
    );
    fs::remove_file(scratch.0.join("kind/start-form.lock")).unwrap();
    check("no lock", "kind/start-form.lock is no regular file");
    fs::remove_file(&receipt).unwrap();
    check("no receipt", "kind.seed is no regular file");
}

#[test]
fn arguments_of_another_form_read_the_usage_line_behind_exit_2_and_write_no_entry() {
    let scratch = made();
    let [lock, listing] = laid_kind(&scratch, "adapted-lock\n", "a v1\nb v1\n");
    let upper = lock.to_uppercase();
    let rows: [&[&str]; 15] = [
        &[],
        &["check"],
        &["check", "kind", "kind"],
        &["check", "kind", &lock],
        &["check", "kind", &lock, &listing],
        &["lock"],
        &["lock", "kind", "kind"],
        &["listing"],
        &["listing", "kind", "kind"],
        &["verify", "kind"],
        &["seed", "kind", COMMIT, &lock],
        &["seed", "kind", COMMIT, &lock, &listing, "more"],
        &["seed", "kind", &COMMIT[1..], &lock, &listing],
        &["seed", "kind", COMMIT, &upper, &listing],
        &["seed", "kind", COMMIT, &lock, COMMIT],
    ];
    for row in rows {
        let read = ran(&scratch.0, "022", row);
        assert_eq!(read, (Some(2), String::new(), USAGE.to_owned()), "{row:?}");
    }
    let names: Vec<_> = (fs::read_dir(&scratch.0).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["kind"]);
}

#[test]
fn a_refusal_that_names_a_kind_whose_name_ends_at_a_line_end_is_one_line() {
    let scratch = made();
    fs::create_dir(scratch.0.join("kind\n")).unwrap();
    assert_eq!(
        ran(&scratch.0, "022", &["check", "kind\n"]),
        refused("kind\\n.seed is no regular file")
    );
    let digest = hexdigest(b"x");
    assert_eq!(
        ran(
            &scratch.0,
            "022",
            &["seed", "kind\n", COMMIT, &digest, &digest]
        ),
        passed(),
        "the tool takes the name with its line end"
    );
    assert!(scratch.0.join("kind\n.seed").is_file());
    assert_eq!(
        ran(
            &scratch.0,
            "022",
            &["seed", "kind\n", COMMIT, &digest, &digest]
        ),
        refused("kind\\n.seed stands, the receipt of an earlier seeding")
    );
}

#[test]
fn a_seeding_under_a_file_size_limit_of_no_byte_ends_with_exit_1_and_one_line() {
    let scratch = made();
    let [lock, listing] = laid_kind(&scratch, "adapted-lock\n", "a v1\nb v1\n");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .arg("kind-receipt")
        .args(["seed", "kind", COMMIT, &lock, &listing])
        .current_dir(&scratch.0);
    crate::pre_push_checks::file_size::started(&mut command, libc::SIG_DFL, Some(0));
    let output = command.output().expect("the tool starts");
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).as_ref(),
            String::from_utf8_lossy(&output.stderr).as_ref()
        ),
        (Some(1), "", "kind-receipt: kind.seed: FileTooLarge\n"),
        "the tool started with SIGXFSZ at its default action"
    );
    assert!(
        fs::symlink_metadata(scratch.0.join("kind.seed")).is_err(),
        "the refused seeding links no receipt"
    );
    let names: Vec<_> = (fs::read_dir(&scratch.0).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["kind"], "the refused seeding leaves no staged file");
    assert_eq!(
        ran(
            &scratch.0,
            "022",
            &["seed", "kind", COMMIT, &lock, &listing]
        ),
        passed(),
        "the same seeding with no file size limit"
    );
}

#[test]
fn a_refusal_or_a_usage_line_that_cannot_be_written_ends_with_exit_120() {
    let scratch = made();
    laid_kind(&scratch, "adapted-lock\n", "a v1\nb v1\n");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rows: [(&[&str], i32); 2] = [(&["check", "kind"], 1), (&["verify", "kind"], 2)];
    for (args, written) in rows {
        let started = |full: bool| {
            let mut command = Command::new(BINARY);
            command
                .arg(&top)
                .arg("kind-receipt")
                .args(args)
                .current_dir(&scratch.0);
            if full {
                let sink = fs::OpenOptions::new().write(true).open("/dev/full");
                command.stderr(sink.expect("/dev/full opens for writing"));
            }
            command.output().expect("the tool starts").status.code()
        };
        assert_eq!(started(false), Some(written), "{args:?}: its line written");
        assert_eq!(started(true), Some(120), "{args:?}: standard error is full");
    }
}

#[test]
fn each_start_of_the_tool_in_the_cell_s_recipe_runs_the_built_tool_with_the_words_it_takes() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let mut starts: Vec<&str> = (recipe.lines())
        .map(str::trim)
        .filter(|line| line.contains("scripts/tool.sh\" kind-receipt "))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    let word = |word: &'static str| move |line: &&str| line.contains(word);
    let seeding: Vec<&str> = (starts.iter().copied())
        .filter(word(" kind-receipt seed "))
        .collect();
    let checks: Vec<&str> = (starts.iter().copied())
        .filter(word(" kind-receipt check "))
        .collect();
    let reads: Vec<&str> = (starts.iter().copied())
        .filter(|line| word(" kind-receipt lock ")(line) || word(" kind-receipt listing ")(line))
        .collect();
    assert_eq!(seeding.len(), 1, "the recipe's one form of a seeding");
    assert_eq!(
        checks.len(),
        2,
        "a seeding's form of a check and the reader's: {checks:?}"
    );
    assert_eq!(
        reads.len(),
        5,
        "the copy, the two compares and the two digests: {reads:?}"
    );
    assert_eq!(
        seeding.len() + checks.len() + reads.len(),
        starts.len(),
        "each start takes one of the tool's four words: {starts:?}"
    );
    let scratch = made();
    let (kept_lock, kept_listing) = ("adapted-lock\n", "a v1\nb v1\n");
    let [lock, listing] = laid_kind(&scratch, kept_lock, kept_listing);
    fs::create_dir(scratch.0.join("scripts")).unwrap();
    let launcher = "#!/bin/bash\nexec \"$BUILT_TOOLS\" \"$TOP_LEVEL\" \"$@\"\n";
    fs::write(scratch.0.join("scripts/tool.sh"), launcher).unwrap();
    let kind = scratch.0.join("kind");
    let tree = scratch.0.join("tree");
    fs::create_dir(&tree).unwrap();
    let started = |line: &str| {
        let copy = tree.join("Cargo.lock");
        let _ = fs::remove_file(&copy);
        if !line.contains("> Cargo.lock") {
            fs::write(&copy, kept_lock).unwrap();
        }
        let named = "root=\"$ROOT\" kind=\"$KIND\" held=\"$KIND\" head=\"$HEAD\"\n";
        let summed = "whole=\"$LOCK  -\" listed=\"$LISTING  -\" compared=\"$TREE\"\n";
        let told = "printf '%s|%s\\n' \"$locksum\" \"$listsum\"\n";
        let script = ["set -e -o pipefail\n", named, summed, line, "\n", told].concat();
        let output = Command::new("bash")
            .args(["--noprofile", "--norc", "-c", &script])
            .env_clear()
            .env("PATH", searched())
            .env("BUILT_TOOLS", BINARY)
            .env("TOP_LEVEL", &top)
            .env("ROOT", &scratch.0)
            .env("KIND", &kind)
            .env("HEAD", COMMIT)
            .env("LOCK", &lock)
            .env("LISTING", &listing)
            .env("TREE", kept_listing.trim_end())
            .env("CARGO_RESOLVER_LOCKFILE_PATH", "/elsewhere/Cargo.lock")
            .env("LC_ALL", "C")
            .current_dir(&tree)
            .output()
            .expect("bash starts");
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
        (
            output.status.code(),
            text(output.stdout),
            text(output.stderr),
            fs::read_to_string(&copy).ok(),
        )
    };
    let kept = Some(kept_lock.to_owned());
    let quiet = |told: &str| (Some(0), told.to_owned(), String::new(), kept.clone());
    let seeded = started(seeding[0]);
    assert_eq!(seeded, quiet("|\n"), "{}", seeding[0]);
    assert_eq!(
        fs::read_to_string(scratch.0.join("kind.seed")).unwrap(),
        format!("seeded {COMMIT}\n{lock}  start-form.lock\n{listing}  closure.txt\n")
    );
    for line in checks.iter().chain(&reads) {
        let told = match line.split_once('=') {
            Some(("locksum", _)) => format!("{lock}  -|\n"),
            Some(("listsum", _)) => format!("|{listing}  -\n"),
            _ => "|\n".to_owned(),
        };
        assert_eq!(started(line), quiet(&told), "{line}");
    }
    fs::write(kind.join("closure.txt"), "a v1\nc v2\n").unwrap();
    let refusal = format!(
        "kind-receipt: {} is not the receipt of start-form.lock and closure.txt in {}\n",
        scratch.0.join("kind.seed").display(),
        kind.display()
    );
    for line in checks.iter().chain(&reads) {
        let (code, out, err, copy) = started(line);
        let copied = match line.contains("> Cargo.lock") {
            true => Some(String::new()),
            false => kept.clone(),
        };
        assert_eq!(
            (code, out.as_str(), err.contains(&refusal), copy),
            (Some(1), "", true, copied),
            "{line}, with the listing replaced: {err}"
        );
    }
}

fn publishing_blocks(recipe: &str) -> [&str; 2] {
    let mut fenced = (recipe.split("\n```bash\n").skip(1))
        .map(|rest| rest.split_once("\n```\n").expect("a block's end").0);
    [(); 2].map(|()| fenced.next().expect("two publishing blocks"))
}

fn searched() -> std::ffi::OsString {
    std::env::var_os("PATH").expect("the case runs with PATH set")
}

fn regular_of(block: &str) -> String {
    let body = lines_between(block, "\nregular() {\n", "\n}\n");
    format!("regular() {{\n{body}\n}}\n")
}

fn lines_between<'a>(block: &'a str, from: &str, to: &str) -> &'a str {
    let start = block.rfind(from).expect("the opening line") + from.len();
    let end = block[start..].find(to).expect("the closing line");
    &block[start..start + end]
}

const NUMBERED: &str = concat!(
    "#!/bin/bash\n",
    "at=$(($(wc -l < \"$0.starts\") + 1))\n",
    "printf '%s\\n' \"$2\" >> \"$0.starts\"\n",
    "if test -e \"$0.ahead.$at\"; then bash \"$0.ahead.$at\" || exit; echo \"ahead $at\" >> \"$0.events\"; fi\n",
    "\"$BUILT_TOOLS\" \"$TOP_LEVEL\" \"$@\" || exit\n",
    "if test -e \"$0.behind.$at\"; then bash \"$0.behind.$at\" || exit; echo \"behind $at\" >> \"$0.events\"; fi\n",
);
const EXCHANGE: &str =
    "mv -T \"$KIND/$NAME\" \"$ASIDE\" && printf '%s' \"$OTHER\" > \"$KIND/$NAME\"\n";
const TAKEN_BACK: &str = "mv -f -T \"$ASIDE\" \"$KIND/$NAME\"\n";
const WRITTEN: &str = "printf '%s' \"$OTHER\" > \"$MINE\"\n";
const FIFO: &str = "mv -T \"$KIND/$NAME\" \"$ASIDE\" && mkfifo \"$KIND/$NAME\"\n";
const STAND_INS: &str = "overlaid() { :; }\nconfigured() { :; }\nlisting() { printf '%s' \"$LISTING\"; test ! -e \"$ROOT/listing.fails\"; }\n";
const NAMED: &str = "root=\"$ROOT\" kind=\"$KIND\" head=\"$HEAD\" listed=\"${LISTING%$'\\n'}\"\n";
const LIMITED: &str = concat!(
    "if test -n \"$AT\"; then\n",
    "SOFT=\"$(ulimit -S -n)\"\n",
    "trap 'case \"$BASH_COMMAND\" in \"$AT\"*) ulimit -S -n 3 ;; *) ulimit -S -n \"$SOFT\" ;; esac' DEBUG\n",
    "fi\n",
);
const KEPT_LOCK: &str = "adapted-lock\n";
const KEPT_LISTING: &str = "a v1\nb v1\n";
const OTHER_LOCK: &str = "other-lock\n";
const OTHER_LISTING: &str = "a v1\nc v2\n";
const LOCK_NAME: &str = "start-form.lock";
const LISTING_NAME: &str = "closure.txt";

fn other_of(name: &str) -> &'static str {
    match name {
        LOCK_NAME => OTHER_LOCK,
        _ => OTHER_LISTING,
    }
}

struct BlockRead {
    script: String,
    copies: bool,
    starts: usize,
}

fn reads_of(recipe: &str) -> [BlockRead; 4] {
    let [first, later] = publishing_blocks(recipe);
    let set = "(\nset -e -o pipefail\n";
    assert!(
        first.starts_with(set) && later.starts_with(set),
        "each block opens with the options its lines run under"
    );
    let set = &set[2..];
    let opening = "if test -e \"$kind/start-form.lock\"; then\n";
    let further = lines_between(first, opening, "else\n");
    let compared = {
        let from = later.rfind("\ndepends ").expect("the last depends line") + 1;
        let from = from + later[from..].find('\n').expect("that line's end") + 1;
        let to = later.find("\nlane=").expect("the lane build");
        &later[from..to]
    };
    let second = |block: &str| {
        let both = "\nregular \"$kind/start-form.lock\" \"$kind/closure.txt\"\n";
        let end = "if regular \"$copy\" \"$kept\" \"$pair\"; then\n";
        format!(
            "{}printf '%s\\n' \"$sums\"\n",
            lines_between(block, both, end)
        )
    };
    let of = |block: &str, lines: String, copies: bool| {
        let starts = lines.matches("scripts/tool.sh\" kind-receipt ").count();
        let script = [set, NAMED, &regular_of(block), STAND_INS, LIMITED, &lines].concat();
        BlockRead {
            script,
            copies,
            starts,
        }
    };
    [
        of(first, format!("{opening}{further}fi\n"), true),
        of(later, compared.to_owned(), false),
        of(first, second(first), false),
        of(later, second(later), false),
    ]
}

struct Stage {
    scratch: Scratch,
    kind: PathBuf,
    tree: PathBuf,
    sums: [String; 2],
    tree_lock: String,
}

struct Ran {
    exit: Option<i32>,
    out: String,
    err: String,
    starts: Vec<String>,
    events: Vec<String>,
    copy: Option<String>,
}

impl Stage {
    fn new(lock: &str, listing: &str) -> Self {
        let scratch = made();
        let sums = laid_kind(&scratch, lock, listing);
        let (kind, tree) = (scratch.0.join("kind"), scratch.0.join("tree"));
        fs::create_dir(&tree).unwrap();
        fs::create_dir(scratch.0.join("scripts")).unwrap();
        fs::write(scratch.0.join("scripts/tool.sh"), NUMBERED).unwrap();
        let seeded = ran(
            &scratch.0,
            "022",
            &["seed", "kind", COMMIT, &sums[0], &sums[1]],
        );
        assert_eq!(seeded, passed(), "the seeding");
        Self {
            scratch,
            kind,
            tree,
            sums,
            tree_lock: String::new(),
        }
    }

    fn hook(&self, when: &str, at: usize, text: &str) {
        let name = format!("scripts/tool.sh.{when}.{at}");
        fs::write(self.scratch.0.join(name), text).unwrap();
    }

    fn aside(&self) -> PathBuf {
        self.scratch.0.join("aside")
    }

    fn mine(&self) -> PathBuf {
        self.scratch.0.join("mine")
    }

    fn run(&self, read: &BlockRead, tree_listing: &str, name: &str, at: &str) -> Ran {
        let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        fs::write(self.scratch.0.join("scripts/tool.sh.starts"), "").unwrap();
        fs::write(self.scratch.0.join("scripts/tool.sh.events"), "").unwrap();
        let output = Command::new("timeout")
            .args(["-k", "5", "60", "bash", "--noprofile", "--norc", "-c"])
            .arg(&read.script)
            .env_clear()
            .env("PATH", searched())
            .env("BUILT_TOOLS", BINARY)
            .env("TOP_LEVEL", &top)
            .env("ROOT", &self.scratch.0)
            .env("KIND", &self.kind)
            .env("HEAD", COMMIT)
            .env("LISTING", tree_listing)
            .env("NAME", name)
            .env("OTHER", other_of(name))
            .env("ASIDE", self.aside())
            .env("MINE", self.mine())
            .env("AT", at)
            .env("LC_ALL", "C")
            .current_dir(&self.tree)
            .output()
            .expect("bash starts");
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        let starts = fs::read_to_string(self.scratch.0.join("scripts/tool.sh.starts")).unwrap();
        let events = fs::read_to_string(self.scratch.0.join("scripts/tool.sh.events")).unwrap();
        Ran {
            exit: output.status.code(),
            out: text(output.stdout),
            err: text(output.stderr),
            starts: starts.lines().map(str::to_owned).collect(),
            events: events.lines().map(str::to_owned).collect(),
            copy: fs::read_to_string(self.tree.join("Cargo.lock")).ok(),
        }
    }

    fn restored(&self, name: &str) {
        if self.aside().exists() {
            let _ = fs::remove_file(self.kind.join(name));
            fs::rename(self.aside(), self.kind.join(name)).unwrap();
        }
        let checked = ran(&self.scratch.0, "022", &["check", "kind"]);
        assert_eq!(checked, passed(), "the kind as seeded");
    }

    fn told(&self, read: &BlockRead, ran: &Ran) -> String {
        let mut said = vec![format!("exit {:?}", ran.exit)];
        said.push(format!("starts {:?}", ran.starts));
        let kind = self.kind.display();
        let unreceipted = format!(
            "kind-receipt: {} is not the receipt of start-form.lock and closure.txt in {kind}\n",
            self.scratch.0.join("kind.seed").display()
        );
        if ran.err.contains(&unreceipted) {
            said.push("the tool refuses the kind".to_owned());
        }
        for name in [LOCK_NAME, LISTING_NAME] {
            let irregular = format!("kind-receipt: {kind}/{name} is no regular file\n");
            if ran.err.contains(&irregular) {
                said.push(format!("the tool refuses {name} as no regular file"));
            }
        }
        if ran
            .err
            .contains("cannot make pipe for command substitution")
        {
            said.push("bash makes no substitution".to_owned());
        }
        if ran.err.contains("no listing of this tree was taken\n") {
            said.push("the block names no listing".to_owned());
        }
        let undigested = format!("no digest was taken of a kept file of {kind} or of Cargo.lock\n");
        if ran.err.contains(&undigested) {
            said.push("the block names no digest".to_owned());
        }
        let copy = ran.copy.as_deref();
        if read.copies {
            said.push(match copy {
                None => "no working copy".to_owned(),
                Some("") => "an empty working copy".to_owned(),
                Some(KEPT_LOCK) => "the working copy is the seeded lock".to_owned(),
                Some(other) => format!("the working copy is {other:?}"),
            });
        } else if !self.tree_lock.is_empty() && copy != Some(self.tree_lock.as_str()) {
            said.push(format!("the tree's lock is {copy:?}"));
        }
        let record = format!(
            "{}  {kind}/start-form.lock\n{}  Cargo.lock\n{}  {kind}/closure.txt\n",
            self.sums[0],
            hexdigest(self.tree_lock.as_bytes()),
            self.sums[1]
        );
        if ran.out.contains(" differ: ") {
            said.push("the compare ends the block".to_owned());
        } else if ran.out == record {
            said.push("the three digests of the seeded files and the tree's lock".to_owned());
        } else if !ran.out.is_empty() {
            said.push(format!("printed {:?}", ran.out));
        }
        said.join(", ")
    }
}

fn said(exit: i32, starts: &[&str], rest: &[&str]) -> String {
    let mut said = vec![format!("exit Some({exit})"), format!("starts {starts:?}")];
    said.extend(rest.iter().map(|part| (*part).to_owned()));
    said.join(", ")
}

const READS: [(&str, &[&str], &str); 4] = [
    ("a further tree's first read", &["lock", "listing"], ""),
    ("a later build's first read", &["listing"], "tracked-lock\n"),
    (
        "the first block's second read",
        &["lock", "lock", "listing"],
        KEPT_LOCK,
    ),
    (
        "a later block's second read",
        &["lock", "listing"],
        "tracked-lock\n",
    ),
];
const REFUSED: &str = "the tool refuses the kind";
const COPIED: &str = "the working copy is the seeded lock";
const SUMMED: &str = "the three digests of the seeded files and the tree's lock";

fn staged(at: usize) -> Stage {
    let mut stage = Stage::new(KEPT_LOCK, KEPT_LISTING);
    stage.tree_lock = READS[at].2.to_owned();
    if !stage.tree_lock.is_empty() {
        fs::write(stage.tree.join("Cargo.lock"), &stage.tree_lock).unwrap();
    }
    stage
}

fn passing(at: usize) -> String {
    let ends: [&[&str]; 4] = [&[COPIED], &[], &[SUMMED], &[SUMMED]];
    said(0, READS[at].1, ends[at])
}

#[derive(Clone, Copy)]
enum Exchange {
    StandingAt(usize),
    Between(usize),
    BehindLast,
    WrittenBehind(usize),
}

#[test]
fn an_exchange_made_and_taken_back_around_the_check_reaches_no_later_read_of_a_publishing_block() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let reads = reads_of(&recipe);
    let mut found = Vec::new();
    let mut wanted = Vec::new();
    for (at, read) in reads.iter().enumerate() {
        let (title, words, _) = READS[at];
        assert_eq!(read.starts, words.len(), "{title}: its starts of the tool");
        let stage = staged(at);
        let ran = stage.run(read, KEPT_LISTING, "", "");
        found.push(format!("{title}, no exchange: {}", stage.told(read, &ran)));
        wanted.push(format!("{title}, no exchange: {}", passing(at)));
        if at < 2 {
            let stage = staged(at);
            let ran = stage.run(read, OTHER_LISTING, "", "");
            let copied: &[&str] = if read.copies { &[COPIED] } else { &[] };
            let ended = [copied, &["the compare ends the block"]].concat();
            found.push(format!(
                "{title}, another listing: {}",
                stage.told(read, &ran)
            ));
            wanted.push(format!(
                "{title}, another listing: {}",
                said(1, words, &ended)
            ));
        }
        if at == 0 {
            let stage = staged(at);
            fs::write(stage.scratch.0.join("listing.fails"), "").unwrap();
            let ran = stage.run(read, KEPT_LISTING, "", "");
            let row = "a listing that prints the kind's and fails";
            found.push(format!("{title}, {row}: {}", stage.told(read, &ran)));
            wanted.push(format!(
                "{title}, {row}: {}",
                said(1, &words[..1], &[COPIED])
            ));
        }
        if at == 2 {
            let mut stage = staged(at);
            stage.tree_lock = OTHER_LOCK.to_owned();
            fs::write(stage.tree.join("Cargo.lock"), OTHER_LOCK).unwrap();
            let ran = stage.run(read, KEPT_LISTING, "", "");
            let row = "a working copy of other bytes";
            let ended = said(1, &words[..1], &["the compare ends the block"]);
            found.push(format!("{title}, {row}: {}", stage.told(read, &ran)));
            wanted.push(format!("{title}, {row}: {ended}"));
        }
        let last = words.len();
        let mut rows = Vec::new();
        for name in [LOCK_NAME, LISTING_NAME] {
            rows.extend((1..=last).map(|start| (name, Exchange::StandingAt(start))));
            rows.extend((1..last).map(|start| (name, Exchange::Between(start))));
            rows.push((name, Exchange::BehindLast));
            rows.extend((1..=last).map(|start| (name, Exchange::WrittenBehind(start))));
        }
        for (name, exchange) in rows {
            let stage = staged(at);
            let refused_at = |start: usize| {
                let copy = match start {
                    1 => "an empty working copy",
                    _ => COPIED,
                };
                let copied: &[&str] = if read.copies { &[copy] } else { &[] };
                said(1, &words[..start], &[&[REFUSED], copied].concat())
            };
            let (row, want) = match exchange {
                Exchange::StandingAt(start) => {
                    stage.hook("ahead", start, EXCHANGE);
                    (format!("standing at start {start}"), refused_at(start))
                }
                Exchange::Between(start) => {
                    stage.hook("behind", start, EXCHANGE);
                    stage.hook("ahead", start + 1, TAKEN_BACK);
                    let row = format!("made behind start {start} and taken back ahead of the next");
                    (row, passing(at))
                }
                Exchange::BehindLast => {
                    stage.hook("behind", last, EXCHANGE);
                    ("made behind the last start".to_owned(), passing(at))
                }
                Exchange::WrittenBehind(start) => {
                    fs::rename(stage.kind.join(name), stage.aside()).unwrap();
                    fs::copy(stage.aside(), stage.mine()).unwrap();
                    fs::hard_link(stage.mine(), stage.kind.join(name)).unwrap();
                    stage.hook("behind", start, WRITTEN);
                    let row = format!(
                        "a file of the kept bytes at the name, written in place behind start {start}"
                    );
                    let want = match start == last {
                        true => passing(at),
                        false => refused_at(start + 1),
                    };
                    (row, want)
                }
            };
            let ran = stage.run(read, KEPT_LISTING, name, "");
            let told = stage.told(read, &ran);
            let hooked: Vec<String> = match exchange {
                Exchange::StandingAt(start) => vec![format!("ahead {start}")],
                Exchange::Between(start) => {
                    vec![format!("behind {start}"), format!("ahead {}", start + 1)]
                }
                Exchange::BehindLast => vec![format!("behind {last}")],
                Exchange::WrittenBehind(start) => vec![format!("behind {start}")],
            };
            if let Exchange::BehindLast = exchange {
                assert_eq!(
                    (
                        stage.aside().is_file(),
                        fs::read_to_string(stage.kind.join(name)).ok()
                    ),
                    (true, Some(other_of(name).to_owned())),
                    "{title}, {name}, {row}: the exchange stands behind the last start"
                );
            }
            if let Exchange::WrittenBehind(_) = exchange {
                assert_eq!(
                    fs::read_to_string(stage.mine()).unwrap(),
                    other_of(name),
                    "{title}, {name}, {row}: the write in place ran"
                );
            }
            stage.restored(name);
            found.push(format!(
                "{title}, {name}, {row}: {told}, hooks {:?}",
                ran.events
            ));
            wanted.push(format!("{title}, {name}, {row}: {want}, hooks {hooked:?}"));
        }
    }
    assert_eq!(
        found, wanted,
        "each byte of a kept file that a block takes is the tool's output behind its judgment: a \
         file of other bytes that stands at a kept name at a start ends the block at the tool's \
         refusal, with no byte of it in the working copy, no compare passed and no digest \
         printed, and an exchange or a write in place that no start meets reaches no copy, \
         compare or printed digest"
    );
}

#[test]
fn a_fifo_put_at_a_kept_name_behind_a_block_s_test_of_it_ends_each_read_at_the_tool_s_refusal() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let mut found = Vec::new();
    let mut wanted = Vec::new();
    for (at, read) in reads_of(&recipe).iter().enumerate() {
        let (title, words, _) = READS[at];
        for name in [LOCK_NAME, LISTING_NAME] {
            let stage = staged(at);
            stage.hook("ahead", 1, FIFO);
            let ran = stage.run(read, KEPT_LISTING, name, "");
            let told = stage.told(read, &ran);
            stage.restored(name);
            let refusal = format!("the tool refuses {name} as no regular file");
            let copied: &[&str] = if read.copies {
                &["an empty working copy"]
            } else {
                &[]
            };
            let want = said(1, &words[..1], &[&[refusal.as_str()], copied].concat());
            found.push(format!("{title}, {name}: {told}"));
            wanted.push(format!("{title}, {name}: {want}"));
        }
    }
    assert_eq!(
        found, wanted,
        "the tool opens a kept name without waiting for a writer, so a FIFO put there behind \
         `regular` ends the block at the tool's line inside the case's 60 seconds"
    );
}

#[test]
fn a_launcher_that_fails_at_a_start_ends_each_read_with_no_digest_printed() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let silent: [&[i32]; 4] = [&[127, 1], &[1], &[1, 127, 127], &[127, 127]];
    let mut found = Vec::new();
    let mut wanted = Vec::new();
    for (at, read) in reads_of(&recipe).iter().enumerate() {
        let (title, words, _) = READS[at];
        for start in 1..=words.len() {
            let copied = |first: &'static str| -> Vec<&str> {
                match (read.copies, start) {
                    (false, _) => Vec::new(),
                    (true, 1) => vec![first],
                    (true, _) => vec![COPIED],
                }
            };
            let stage = staged(at);
            stage.hook("ahead", start, "exit 127\n");
            let ran = stage.run(read, KEPT_LISTING, "", "");
            let row = format!("{title}, start {start} exits 127 with no output");
            let want = said(
                silent[at][start - 1],
                &words[..start],
                &copied("an empty working copy"),
            );
            found.push(format!("{row}: {}", stage.told(read, &ran)));
            wanted.push(format!("{row}: {want}"));
            let stage = staged(at);
            stage.hook("behind", start, "exit 1\n");
            let ran = stage.run(read, KEPT_LISTING, "", "");
            let row = format!("{title}, start {start} writes the kept bytes and exits 1");
            let want = said(1, &words[..start], &copied(COPIED));
            found.push(format!("{row}: {}", stage.told(read, &ran)));
            wanted.push(format!("{row}: {want}"));
        }
    }
    assert_eq!(
        found, wanted,
        "a start that fails ends the block at its line, whether it wrote no byte or every byte: \
         no later start is made and no digest is printed"
    );
}

#[test]
fn a_substitution_that_bash_cannot_make_ends_a_read_at_the_guard_of_its_name() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let reads = reads_of(&recipe);
    let unmade = "bash makes no substitution";
    let unlisted = "the block names no listing";
    let undigested = "the block names no digest";
    let mut found = Vec::new();
    let mut wanted = Vec::new();
    let mut row = |name: String, read: String, want: String| {
        found.push(format!("{name}: {read}"));
        wanted.push(format!("{name}: {want}"));
    };
    for (at, taken) in [(0, &["lock"][..]), (1, &[][..])] {
        let (title, _, _) = READS[at];
        let read = &reads[at];
        let copied: &[&str] = if read.copies { &[COPIED] } else { &[] };
        let ended = [&[unmade, unlisted], copied].concat();
        let stage = staged(at);
        let ran = stage.run(read, KEPT_LISTING, "", "compared=");
        let name = format!("{title}, the tree's listing is not taken");
        row(name, stage.told(read, &ran), said(1, taken, &ended));
        let stage = Stage::new(KEPT_LOCK, "\n");
        fs::write(stage.tree.join("Cargo.lock"), KEPT_LOCK).unwrap();
        if read.copies {
            fs::remove_file(stage.tree.join("Cargo.lock")).unwrap();
        }
        let ran = stage.run(read, "\n", "", "compared=");
        let name =
            format!("{title}, the tree's listing is not taken and the kind's is one line end");
        row(name, stage.told(read, &ran), said(1, taken, &ended));
    }
    for at in [2, 3] {
        let (title, words, _) = READS[at];
        let read = &reads[at];
        let digests = &words[words.len() - 2..];
        let compare = &words[..words.len() - 2];
        for (statement, made) in [
            ("locksum=", &digests[1..]),
            ("listsum=", &digests[..1]),
            ("treesum=", digests),
        ] {
            let stage = staged(at);
            let ran = stage.run(read, KEPT_LISTING, "", statement);
            let starts = [compare, made].concat();
            let name = format!("{title}, {statement} is not made");
            let want = said(1, &starts, &[unmade, undigested]);
            row(name, stage.told(read, &ran), want);
        }
        let stage = staged(at);
        let ran = stage.run(read, KEPT_LISTING, "", "sums=");
        let name = format!("{title}, the limit stands at the statement that composes the record");
        row(name, stage.told(read, &ran), passing(at));
    }
    assert_eq!(
        found, wanted,
        "where bash cannot make the pipe of a command substitution, the name takes no value at \
         status 0 and starts nothing; the guard behind each such name ends the block, and the \
         statement that composes the record holds no substitution"
    );
}

#[test]
fn lock_and_listing_write_the_kept_file_s_bytes_behind_the_check_and_no_byte_behind_a_refusal() {
    let scratch = made();
    let [lock, listing] = laid_kind(&scratch, KEPT_LOCK, KEPT_LISTING);
    let seed = ["seed", "kind", COMMIT, lock.as_str(), listing.as_str()];
    assert_eq!(ran(&scratch.0, "022", &seed), passed());
    let wrote = |bytes: &str| (Some(0), bytes.to_owned(), String::new());
    let words = [("lock", KEPT_LOCK), ("listing", KEPT_LISTING)];
    for (word, bytes) in words {
        assert_eq!(
            ran(&scratch.0, "022", &[word, "kind"]),
            wrote(bytes),
            "{word}"
        );
    }
    let kind = scratch.0.join("kind");
    let aside = scratch.0.join("aside");
    let unreceipted = "kind.seed is not the receipt of start-form.lock and closure.txt in kind";
    for (name, kept) in [(LOCK_NAME, KEPT_LOCK), (LISTING_NAME, KEPT_LISTING)] {
        let path = kind.join(name);
        let irregular = format!("kind/{name} is no regular file");
        let rows: [(&str, &dyn Fn(), &str); 4] = [
            (
                "other bytes",
                &|| fs::write(&path, other_of(name)).unwrap(),
                unreceipted,
            ),
            ("no entry", &|| (), irregular.as_str()),
            (
                "a link to the kept bytes",
                &|| symlink(&aside, &path).unwrap(),
                irregular.as_str(),
            ),
            (
                "a FIFO",
                &|| {
                    let made = Command::new("mkfifo").arg(&path).status().unwrap();
                    assert!(made.success());
                },
                irregular.as_str(),
            ),
        ];
        for (row, placed, refusal) in rows {
            fs::rename(&path, &aside).unwrap();
            placed();
            for (word, _) in words {
                let read = ran(&scratch.0, "022", &[word, "kind"]);
                assert_eq!(read, refused(refusal), "{word} with {row} at {name}");
            }
            let _ = fs::remove_file(&path);
            fs::rename(&aside, &path).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), kept);
        }
    }
    for (word, bytes) in words {
        assert_eq!(
            ran(&scratch.0, "022", &[word, "kind"]),
            wrote(bytes),
            "{word}"
        );
    }
}

#[test]
fn a_kept_file_of_4194304_bytes_is_written_whole_and_one_byte_longer_is_refused_by_each_word() {
    let most = "k".repeat(1 << 22);
    let longer = "k".repeat((1 << 22) + 1);
    for (word, name) in [("lock", LOCK_NAME), ("listing", LISTING_NAME)] {
        let texts = |long: &str| match name {
            LOCK_NAME => [long.to_owned(), KEPT_LISTING.to_owned()],
            _ => [KEPT_LOCK.to_owned(), long.to_owned()],
        };
        let scratch = made();
        let [lock, listing] = texts(&most);
        let [lock, listing] = laid_kind(&scratch, &lock, &listing);
        let seed = ["seed", "kind", COMMIT, lock.as_str(), listing.as_str()];
        assert_eq!(
            ran(&scratch.0, "022", &seed),
            passed(),
            "{name} at the limit"
        );
        assert_eq!(
            ran(&scratch.0, "022", &["check", "kind"]),
            passed(),
            "{name}"
        );
        let (code, out, err) = ran(&scratch.0, "022", &[word, "kind"]);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{word} at the limit");
        assert!(
            out == most,
            "{word} writes each of the file's 4194304 bytes"
        );
        let scratch = made();
        let [lock, listing] = texts(&longer);
        let [lock, listing] = laid_kind(&scratch, &lock, &listing);
        let seed = ["seed", "kind", COMMIT, lock.as_str(), listing.as_str()];
        assert_eq!(
            ran(&scratch.0, "022", &seed),
            passed(),
            "{name}, one byte longer"
        );
        let refusal = format!("kind/{name} holds more than 4194304 bytes");
        for word in ["check", "lock", "listing"] {
            let read = ran(&scratch.0, "022", &[word, "kind"]);
            assert_eq!(read, refused(&refusal), "{word}: {name}, one byte longer");
        }
    }
}

fn word_of(scratch: &Scratch, word: &str) -> Command {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .args(["kind-receipt", word, "kind"])
        .current_dir(&scratch.0);
    command
}

fn outruns_the_pipe(out: &std::process::ChildStdout, bytes: usize) {
    use std::os::fd::AsRawFd;
    // SAFETY: `fcntl` with `F_GETPIPE_SZ` takes a descriptor and touches no memory of the caller.
    let room = unsafe { libc::fcntl(out.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let room = usize::try_from(room).expect("the pipe's capacity reads");
    assert!(
        room + 1 < bytes,
        "a pipe of {room} bytes and the one byte read leave the tool in its write of {bytes} bytes"
    );
}

#[test]
fn lock_and_listing_write_a_kept_file_that_is_no_text_byte_for_byte() {
    let scratch = made();
    let kind = scratch.0.join("kind");
    fs::create_dir(&kind).unwrap();
    let lock: &[u8] = b"lock \0\xff\xfe\n";
    let listing: &[u8] = b"listing \x80\0\xc3\n";
    fs::write(kind.join(LOCK_NAME), lock).unwrap();
    fs::write(kind.join(LISTING_NAME), listing).unwrap();
    let sums = [hexdigest(lock), hexdigest(listing)];
    let seed = ["seed", "kind", COMMIT, sums[0].as_str(), sums[1].as_str()];
    assert_eq!(ran(&scratch.0, "022", &seed), passed());
    for (word, bytes) in [("lock", lock), ("listing", listing)] {
        let output = word_of(&scratch, word).output().expect("the tool starts");
        let told = (output.status.code(), output.stdout, output.stderr);
        assert_eq!(told, (Some(0), bytes.to_vec(), Vec::new()), "{word}");
    }
}

#[test]
fn a_file_written_in_place_while_a_word_s_reader_waits_reaches_no_byte_the_word_writes() {
    let long = "l".repeat(2 << 20);
    let scratch = made();
    let [lock, listing] = laid_kind(&scratch, &long, KEPT_LISTING);
    let seed = ["seed", "kind", COMMIT, lock.as_str(), listing.as_str()];
    assert_eq!(ran(&scratch.0, "022", &seed), passed());
    let mut child = word_of(&scratch, "lock")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let mut out = child.stdout.take().expect("the tool's standard output");
    outruns_the_pipe(&out, long.len());
    let mut first = [0; 1];
    out.read_exact(&mut first).expect("the first byte");
    fs::write(scratch.0.join("kind/start-form.lock"), "o".repeat(2 << 20)).unwrap();
    let mut rest = Vec::new();
    out.read_to_end(&mut rest).expect("the other bytes");
    let ended = child.wait_with_output().expect("the tool ends");
    assert_eq!(
        (ended.status.code(), ended.stderr.as_slice()),
        (Some(0), &b""[..])
    );
    assert!(
        first[0] == b'l' && rest == long.as_bytes()[1..],
        "the bytes behind the first are the seeded lock's, with the file rewritten in place \
         while the tool waited on a full pipe"
    );
}

#[test]
fn a_write_to_standard_output_that_fails_is_one_line_behind_exit_120() {
    let long = "l".repeat(2 << 20);
    let scratch = made();
    let [lock, listing] = laid_kind(&scratch, &long, KEPT_LISTING);
    let seed = ["seed", "kind", COMMIT, lock.as_str(), listing.as_str()];
    assert_eq!(ran(&scratch.0, "022", &seed), passed());
    let line = |kind: &str| format!("kind-receipt: standard output: {kind}\n");
    let told = |ended: std::process::Output| {
        let err = String::from_utf8_lossy(&ended.stderr).into_owned();
        (ended.status.code(), err)
    };
    for word in ["lock", "listing"] {
        let full = fs::OpenOptions::new().write(true).open("/dev/full");
        let ended = word_of(&scratch, word)
            .stdout(full.expect("/dev/full opens for writing"))
            .output()
            .expect("the tool starts");
        assert_eq!(
            told(ended),
            (Some(120), line("StorageFull")),
            "{word}: /dev/full"
        );
        let read_only = fs::File::open("/dev/null").expect("/dev/null opens for reading");
        let ended = word_of(&scratch, word)
            .stdout(read_only)
            .output()
            .expect("the tool starts");
        let (code, err) = told(ended);
        assert_eq!(
            code,
            Some(120),
            "{word}: a descriptor open for reading alone"
        );
        assert!(err.starts_with("kind-receipt: standard output: "), "{err}");
    }
    let mut child = word_of(&scratch, "lock")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let mut out = child.stdout.take().expect("the tool's standard output");
    outruns_the_pipe(&out, long.len());
    let mut first = [0; 1];
    out.read_exact(&mut first).expect("the first byte");
    drop(out);
    let ended = child.wait_with_output().expect("the tool ends");
    assert_eq!(
        told(ended),
        (Some(120), line("BrokenPipe")),
        "a reader that ends behind the first byte of a lock of 2 MiB"
    );
    let into = fs::File::create(scratch.0.join("copy")).unwrap();
    let mut command = word_of(&scratch, "lock");
    command.stdout(into);
    crate::pre_push_checks::file_size::started(&mut command, libc::SIG_DFL, Some(0));
    let ended = command.output().expect("the tool starts");
    assert_eq!(
        told(ended),
        (Some(120), line("FileTooLarge")),
        "a file size limit of no byte"
    );
    let closed = Command::new("/bin/sh")
        .args(["-c", "exec \"$@\" >&-", "sh", BINARY])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(["kind-receipt", "lock", "kind"])
        .current_dir(&scratch.0)
        .output()
        .expect("the tool starts");
    assert_eq!(
        told(closed),
        (Some(0), String::new()),
        "a start with standard output closed writes to the /dev/null that the Rust runtime \
         opens there, so it exits 0 and delivers no byte"
    );
}

#[test]
fn a_working_copy_rewritten_behind_its_compare_ends_the_first_block_s_second_read() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let reads = reads_of(&recipe);
    let (at, read) = (2, &reads[2]);
    let (title, words, _) = READS[at];
    let stage = staged(at);
    let whole = stage.run(read, KEPT_LISTING, "", "");
    assert_eq!(stage.told(read, &whole), passing(at), "{title}, as staged");

    let stage = staged(at);
    stage.hook("ahead", 2, "printf 'other-lock\\n' > Cargo.lock\n");
    let ran = stage.run(read, KEPT_LISTING, "", "");
    assert_eq!(
        ran.events,
        ["ahead 2"],
        "the rewrite ran behind the compare's start"
    );
    assert_eq!(
        ran.copy.as_deref(),
        Some(OTHER_LOCK),
        "the rewritten working copy"
    );
    let ended = format!(
        "Cargo.lock holds other bytes than the kept lock of {} behind its compare\n",
        stage.kind.display()
    );
    assert_eq!((ran.exit, ran.out.as_str()), (Some(1), ""), "{}", ran.err);
    assert_eq!(ran.err, ended, "{title}");
    assert_eq!(
        ran.starts, words,
        "each start of the read ran ahead of the end"
    );
}
