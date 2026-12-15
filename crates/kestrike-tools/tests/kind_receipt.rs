#![cfg(target_os = "linux")]

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";
const USAGE: &str = "usage: kind-receipt check KIND [LOCK-SHA256 LISTING-SHA256] | kind-receipt seed KIND COMMIT LOCK-SHA256 LISTING-SHA256\n";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("kind-receipt-", &root).expect("the scratch directory is made"))
    }

    fn kind(&self, lock: &str, listing: &str) -> [String; 2] {
        let kind = self.0.join("kind");
        fs::create_dir(&kind).unwrap();
        fs::write(kind.join("start-form.lock"), lock).unwrap();
        fs::write(kind.join("closure.txt"), listing).unwrap();
        [hexdigest(lock.as_bytes()), hexdigest(listing.as_bytes())]
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ran(dir: &Path, umask: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("/bin/sh")
        .args([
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
        let scratch = Scratch::new();
        let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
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
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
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
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
    let upper = lock.to_uppercase();
    let rows: [&[&str]; 13] = [
        &[],
        &["check"],
        &["check", "kind", "kind"],
        &["check", "kind", &lock],
        &["check", "kind", &lock, &listing, "more"],
        &["check", "kind", &upper, &listing],
        &["check", "kind", &lock, COMMIT],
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
    let scratch = Scratch::new();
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
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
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
    let scratch = Scratch::new();
    scratch.kind("adapted-lock\n", "a v1\nb v1\n");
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
    let seeds = |line: &&str| line.contains(" kind-receipt seed ");
    let (seeding, checks): (Vec<&str>, Vec<&str>) = starts.into_iter().partition(seeds);
    assert_eq!(seeding.len(), 1, "the recipe's one form of a seeding");
    assert_eq!(
        checks.len(),
        3,
        "a seeding's form of a check, the form that names the held files' digests and the reader's: {checks:?}"
    );
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
    fs::create_dir(scratch.0.join("scripts")).unwrap();
    let launcher = "#!/bin/bash\nexec \"$BUILT_TOOLS\" \"$TOP_LEVEL\" \"$@\"\n";
    fs::write(scratch.0.join("scripts/tool.sh"), launcher).unwrap();
    let kind = scratch.0.join("kind");
    let started = |line: &str| {
        let named = "root=\"$ROOT\" kind=\"$KIND\" held=\"$KIND\" head=\"$HEAD\"\n";
        let summed = "whole=\"$LOCK  -\" listed=\"$LISTING  -\" locksum=\"$LOCK  -\" listsum=\"$LISTING  -\"\n";
        let output = Command::new("bash")
            .args(["-c", &["set -e\n", named, summed, line, "\n"].concat()])
            .env("BUILT_TOOLS", BINARY)
            .env("TOP_LEVEL", &top)
            .env("ROOT", &scratch.0)
            .env("KIND", &kind)
            .env("HEAD", COMMIT)
            .env("LOCK", &lock)
            .env("LISTING", &listing)
            .env("CARGO_RESOLVER_LOCKFILE_PATH", "/elsewhere/Cargo.lock")
            .current_dir(&scratch.0)
            .output()
            .expect("bash starts");
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
        (
            output.status.code(),
            text(output.stdout),
            text(output.stderr),
        )
    };
    assert_eq!(started(seeding[0]), passed(), "{}", seeding[0]);
    assert_eq!(
        fs::read_to_string(scratch.0.join("kind.seed")).unwrap(),
        format!("seeded {COMMIT}\n{lock}  start-form.lock\n{listing}  closure.txt\n")
    );
    for check in &checks {
        assert_eq!(started(check), passed(), "{check}");
    }
    fs::write(kind.join("closure.txt"), "a v1\nc v2\n").unwrap();
    let refusal = format!(
        "{} is not the receipt of start-form.lock and closure.txt in {}",
        scratch.0.join("kind.seed").display(),
        kind.display()
    );
    for check in &checks {
        assert_eq!(started(check), refused(&refusal), "{check}");
    }
}

fn publishing_blocks(recipe: &str) -> [&str; 2] {
    let mut fenced = (recipe.split("\n```bash\n").skip(1))
        .map(|rest| rest.split_once("\n```\n").expect("a block's end").0);
    [(); 2].map(|()| fenced.next().expect("two publishing blocks"))
}

fn functions(block: &str) -> String {
    let named = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let opens = |line: &str| {
        let name = line.strip_suffix("() {");
        name.is_some_and(|name| !name.is_empty() && name.bytes().all(named))
    };
    let mut inside = false;
    let mut text = String::new();
    for line in block.lines() {
        inside |= opens(line);
        if inside {
            text += line;
            text.push('\n');
        }
        inside &= line != "}";
    }
    text
}

fn lines_between<'a>(block: &'a str, from: &str, to: &str) -> &'a str {
    let start = block.rfind(from).expect("the opening line") + from.len();
    let end = block[start..].find(to).expect("the closing line");
    &block[start..start + end]
}

const EXCHANGING: &str = concat!(
    "#!/bin/bash\n",
    "if test -e \"$0.ahead\"; then bash \"$0.ahead\" || exit 70; fi\n",
    "\"$BUILT_TOOLS\" \"$TOP_LEVEL\" \"$@\" || exit\n",
    "if test -e \"$0.behind\"; then bash \"$0.behind\" || exit 70; fi\n",
);
const EXCHANGE: &str =
    "mv -T \"$KIND/$NAME\" \"$ASIDE\" && printf '%s' \"$OTHER\" > \"$KIND/$NAME\"\n";
const TAKEN_BACK: &str = "mv -f -T \"$ASIDE\" \"$KIND/$NAME\"\n";
const WRITTEN: &str = "printf '%s' \"$OTHER\" > \"$MINE\"\n";

/// `Exchange` names the kind's file that a test replaces and whether the replacement happens before or after the tool's check.
#[derive(Clone, Copy)]
enum Exchange {
    None,
    /// The exchange begins after the tool's check and ends after the block's lines finish.
    BehindCheck(&'static str),
    /// The exchange begins before the block's lines run and ends before the tool's check starts.
    AheadOfCheck(&'static str),
    /// A byte-for-byte copy occupies the name before the block's lines run. The kept file returns to the name before the tool's check starts. After the check, the copy's contents change in place.
    WrittenBehindCheck(&'static str),
}

#[test]
fn an_exchange_made_and_taken_back_around_the_check_reaches_no_later_read_of_a_publishing_block() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let [first, later] = publishing_blocks(&recipe);
    let (lock, listing) = ("adapted-lock\n", "a v1\nb v1\n");
    let (other_lock, other_listing) = ("other-lock\n", "a v1\nc v2\n");
    let other_of = |name: &str| match name {
        "start-form.lock" => other_lock,
        _ => other_listing,
    };
    let stand_ins =
        "overlaid() { :; }\nconfigured() { :; }\nlisting() { printf '%s' \"$LISTING\"; }\n";
    let further = lines_between(
        first,
        "if test -e \"$kind/start-form.lock\"; then\n",
        "else\n",
    );
    let compared = {
        let from = later.rfind("\ndepends ").expect("the last depends line") + 1;
        let from = from + later[from..].find('\n').expect("that line's end") + 1;
        let to = later.find("\nlane=").expect("the lane build");
        &later[from..to]
    };
    let second = |block: &str| {
        let both = "\nregular \"$kind/start-form.lock\" \"$kind/closure.txt\"\n";
        let read = lines_between(
            block,
            both,
            "if regular \"$copy\" \"$kept\" \"$pair\"; then\n",
        );
        format!("{read}printf '%s\\n' \"$sums\"\n")
    };
    let ran = |block: &str, lines: &str, tree_listing: &str, exchange: Exchange| {
        let scratch = Scratch::new();
        let [lock_sum, listing_sum] = scratch.kind(lock, listing);
        let kind = scratch.0.join("kind");
        let tree = scratch.0.join("tree");
        fs::create_dir(&tree).unwrap();
        fs::create_dir(scratch.0.join("scripts")).unwrap();
        let launcher = scratch.0.join("scripts/tool.sh");
        fs::write(&launcher, EXCHANGING).unwrap();
        let aside = scratch.0.join("aside");
        let mine = scratch.0.join("mine");
        let tool = |args: &[&str]| ran(&scratch.0, "022", args);
        let seeded = tool(&["seed", "kind", COMMIT, &lock_sum, &listing_sum]);
        assert_eq!(seeded, passed(), "the seeding");
        let copies = lines.contains("> Cargo.lock");
        if !copies {
            fs::write(tree.join("Cargo.lock"), lock).unwrap();
        }
        let exchanged = match exchange {
            Exchange::None => None,
            Exchange::BehindCheck(name) => {
                fs::write(scratch.0.join("scripts/tool.sh.behind"), EXCHANGE).unwrap();
                Some(name)
            }
            Exchange::AheadOfCheck(name) => {
                fs::rename(kind.join(name), &aside).unwrap();
                fs::write(kind.join(name), other_of(name)).unwrap();
                fs::write(scratch.0.join("scripts/tool.sh.ahead"), TAKEN_BACK).unwrap();
                Some(name)
            }
            Exchange::WrittenBehindCheck(name) => {
                fs::rename(kind.join(name), &aside).unwrap();
                fs::copy(&aside, &mine).unwrap();
                fs::hard_link(&mine, kind.join(name)).unwrap();
                fs::write(scratch.0.join("scripts/tool.sh.ahead"), TAKEN_BACK).unwrap();
                fs::write(scratch.0.join("scripts/tool.sh.behind"), WRITTEN).unwrap();
                Some(name)
            }
        };
        let named = "set -e -o pipefail\nroot=\"$ROOT\" kind=\"$KIND\" head=\"$HEAD\" listed=\"${LISTING%$'\\n'}\"\n";
        let script = [named, &functions(block), stand_ins, lines].concat();
        let output = Command::new("bash")
            .args(["--noprofile", "--norc", "-c", &script])
            .env("BUILT_TOOLS", BINARY)
            .env("TOP_LEVEL", &top)
            .env("ROOT", &scratch.0)
            .env("KIND", &kind)
            .env("HEAD", COMMIT)
            .env("LISTING", tree_listing)
            .env("NAME", exchanged.unwrap_or(""))
            .env("OTHER", exchanged.map_or("", other_of))
            .env("ASIDE", &aside)
            .env("MINE", &mine)
            .env("LC_ALL", "C")
            .current_dir(&tree)
            .output()
            .expect("bash starts");
        let unchecked = match exchange {
            Exchange::None => false,
            Exchange::BehindCheck(name) => {
                assert!(
                    aside.is_file(),
                    "the exchange of {name} ran behind the check"
                );
                fs::rename(&aside, kind.join(name)).unwrap();
                false
            }
            Exchange::AheadOfCheck(name) => {
                let standing = aside.exists();
                if standing {
                    fs::rename(&aside, kind.join(name)).unwrap();
                }
                standing
            }
            Exchange::WrittenBehindCheck(name) => {
                let standing = aside.exists();
                if standing {
                    fs::rename(&aside, kind.join(name)).unwrap();
                } else {
                    assert_eq!(
                        fs::read_to_string(&mine).unwrap(),
                        other_of(name),
                        "the write in place of the file that stood at {name} ran behind the check"
                    );
                }
                standing
            }
        };
        for hook in ["ahead", "behind"] {
            let _ = fs::remove_file(scratch.0.join(format!("scripts/tool.sh.{hook}")));
        }
        assert_eq!(tool(&["check", "kind"]), passed(), "the kind as seeded");
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        let copied = fs::read_to_string(tree.join("Cargo.lock")).ok();
        let sums = format!(
            "{lock_sum}  {}\n{lock_sum}  Cargo.lock\n{listing_sum}  {}\n",
            kind.join("start-form.lock").display(),
            kind.join("closure.txt").display()
        );
        let refusal = |name: &str| {
            format!(
                "kind-receipt: {} does not hold the digest given for it\n",
                kind.join(name).display()
            )
        };
        let (out, err) = (text(output.stdout), text(output.stderr));
        let mut read = vec![format!("exit {:?}", output.status.code())];
        if unchecked {
            read.push("the lines ended ahead of the check".to_owned());
        }
        match copied.as_deref() {
            Some(copy) if copies && copy == lock => {
                read.push("the working copy is the seeded lock".to_owned());
            }
            Some(copy) if copies => read.push(format!("the working copy is {copy:?}")),
            _ => {}
        }
        if out.contains(" differ: ") {
            read.push("the compare ends the block".to_owned());
        } else if out == sums {
            read.push("the three digests of the seeded files".to_owned());
        } else if !out.is_empty() {
            read.push(format!("printed {out:?}"));
        }
        for name in ["start-form.lock", "closure.txt"] {
            if err == refusal(name) {
                read.push(format!("the tool refuses the digest given for {name}"));
            }
        }
        read.join(", ")
    };

    let (kept_lock, kept_listing) = ("start-form.lock", "closure.txt");
    let copied = "exit Some(0), the working copy is the seeded lock";
    let ended = "exit Some(1), the working copy is the seeded lock, the compare ends the block";
    let refused =
        |name: &str| format!("exit Some(1), the tool refuses the digest given for {name}");
    let summed = "exit Some(0), the three digests of the seeded files";
    let behind = Exchange::BehindCheck;
    let ahead = Exchange::AheadOfCheck;
    let written = Exchange::WrittenBehindCheck;
    let mut found = Vec::new();
    let mut wanted = Vec::new();
    let mut row = |name: String, read: String, want: String| {
        found.push(format!("{name}: {read}"));
        wanted.push(format!("{name}: {want}"));
    };
    for (name, tree, exchange, want) in [
        (
            "the kind's listing, no exchange",
            listing,
            Exchange::None,
            copied.to_owned(),
        ),
        (
            "another listing, no exchange",
            other_listing,
            Exchange::None,
            ended.to_owned(),
        ),
        (
            "the lock exchanged behind the check",
            listing,
            behind(kept_lock),
            copied.to_owned(),
        ),
        (
            "another listing, the kind's exchanged for it behind the check",
            other_listing,
            behind(kept_listing),
            ended.to_owned(),
        ),
        (
            "the lock exchanged ahead of the open",
            listing,
            ahead(kept_lock),
            refused(kept_lock),
        ),
        (
            "the listing exchanged ahead of the open",
            listing,
            ahead(kept_listing),
            refused(kept_listing),
        ),
        (
            "a copy of the lock at its name ahead of the open, written in place behind the check",
            listing,
            written(kept_lock),
            copied.to_owned(),
        ),
        (
            "another listing, written behind the check into a copy of the kind's that stood at its name ahead of the open",
            other_listing,
            written(kept_listing),
            ended.to_owned(),
        ),
    ] {
        let read = ran(first, further, tree, exchange);
        row(format!("a further tree's first read, {name}"), read, want);
    }
    for (name, tree, exchange, want) in [
        (
            "the kind's listing, no exchange",
            listing,
            Exchange::None,
            "exit Some(0)".to_owned(),
        ),
        (
            "another listing, no exchange",
            other_listing,
            Exchange::None,
            "exit Some(1), the compare ends the block".to_owned(),
        ),
        (
            "another listing, the kind's exchanged for it behind the check",
            other_listing,
            behind(kept_listing),
            "exit Some(1), the compare ends the block".to_owned(),
        ),
        (
            "the lock exchanged ahead of the open",
            listing,
            ahead(kept_lock),
            refused(kept_lock),
        ),
        (
            "the listing exchanged ahead of the open",
            listing,
            ahead(kept_listing),
            refused(kept_listing),
        ),
        (
            "another listing, written behind the check into a copy of the kind's that stood at its name ahead of the open",
            other_listing,
            written(kept_listing),
            "exit Some(1), the compare ends the block".to_owned(),
        ),
    ] {
        let read = ran(later, compared, tree, exchange);
        row(format!("a later build's first read, {name}"), read, want);
    }
    for (at, block) in [(1, first), (2, later)] {
        let lines = second(block);
        for (name, exchange, want) in [
            ("no exchange", Exchange::None, summed.to_owned()),
            (
                "the lock exchanged ahead of the digests",
                ahead(kept_lock),
                refused(kept_lock),
            ),
            (
                "the listing exchanged ahead of the digests",
                ahead(kept_listing),
                refused(kept_listing),
            ),
            (
                "the lock exchanged behind the check",
                behind(kept_lock),
                summed.to_owned(),
            ),
            (
                "the listing exchanged behind the check",
                behind(kept_listing),
                summed.to_owned(),
            ),
            (
                "a copy of the lock at its name ahead of the digests, written in place behind the check",
                written(kept_lock),
                summed.to_owned(),
            ),
            (
                "a copy of the listing at its name ahead of the digests, written in place behind the check",
                written(kept_listing),
                summed.to_owned(),
            ),
        ] {
            let read = ran(block, &lines, listing, exchange);
            row(format!("block {at}'s second read, {name}"), read, want);
        }
    }
    assert_eq!(
        found, wanted,
        "each read behind the check takes the bytes the check read: an exchange made behind the \
         check reaches no copy, compare or printed digest, a file exchanged ahead of the \
         block's open and taken back ahead of the check ends the block at the tool's refusal, \
         and a write in place behind the check to a file that stood at a name ahead of the \
         open reaches no copy, compare or printed digest"
    );
}

const STARTING: &str = concat!(
    "#!/bin/bash\n",
    ": > \"$0.started\"\n",
    "exec \"$BUILT_TOOLS\" \"$TOP_LEVEL\" \"$@\"\n",
);

#[test]
fn receipted_starts_the_check_on_two_unnamed_copies_and_ends_ahead_of_it_where_a_copy_s_file_is_not_the_block_s_alone_or_a_kept_file_is_no_regular_file()
 {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let real = std::env::var_os("PATH").expect("a search path");
    let lines = concat!(
        "receipted\n",
        "cmp -- \"$kind/start-form.lock\" /dev/fd/3\n",
        "cmp -- \"$kind/closure.txt\" /dev/fd/4\n",
        "test -z \"$(ls -A -- \"$TMPDIR\")\"\n",
        "echo passed\n",
    );
    let rows: [(&str, Option<&str>, bool, bool); 5] = [
        ("the file that mktemp makes", None, false, true),
        (
            "a file that keeps a second name",
            Some("ln \"$made\" \"$made.kept\""),
            false,
            false,
        ),
        (
            "a file of mode 0644",
            Some("chmod 0644 \"$made\""),
            false,
            false,
        ),
        (
            "a file that holds a byte",
            Some("printf x > \"$made\""),
            false,
            false,
        ),
        ("the listing's name leads to a device", None, true, false),
    ];
    let mut found = Vec::new();
    let mut wanted = Vec::new();
    for (at, block) in publishing_blocks(&recipe).into_iter().enumerate() {
        for (name, step, device, passes) in rows {
            let scratch = Scratch::new();
            let [lock_sum, listing_sum] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
            let kind = scratch.0.join("kind");
            let seeded = ran(
                &scratch.0,
                "022",
                &["seed", "kind", COMMIT, &lock_sum, &listing_sum],
            );
            assert_eq!(seeded, passed(), "the seeding");
            for dir in ["scripts", "bin", "tmp"] {
                fs::create_dir(scratch.0.join(dir)).unwrap();
            }
            let launcher = scratch.0.join("scripts/tool.sh");
            fs::write(&launcher, STARTING).unwrap();
            if let Some(step) = step {
                let stand_in = scratch.0.join("bin/mktemp");
                let text = format!(
                    "#!/bin/bash\nmade=\"$(PATH=\"$REAL\" mktemp)\" && {step} && printf '%s\\n' \"$made\"\n"
                );
                fs::write(&stand_in, text).unwrap();
                fs::set_permissions(&stand_in, Permissions::from_mode(0o755)).unwrap();
            }
            if device {
                fs::remove_file(kind.join("closure.txt")).unwrap();
                symlink("/dev/null", kind.join("closure.txt")).unwrap();
            }
            let mut path = scratch.0.join("bin").into_os_string();
            path.push(":");
            path.push(&real);
            let named = "set -e -o pipefail\nroot=\"$ROOT\" kind=\"$KIND\"\n";
            let script = [named, &functions(block), lines].concat();
            let output = Command::new("bash")
                .args(["--noprofile", "--norc", "-c", &script])
                .env("BUILT_TOOLS", BINARY)
                .env("TOP_LEVEL", &top)
                .env("ROOT", &scratch.0)
                .env("KIND", &kind)
                .env("TMPDIR", scratch.0.join("tmp"))
                .env("PATH", path)
                .env("REAL", &real)
                .env("LC_ALL", "C")
                .current_dir(&scratch.0)
                .output()
                .expect("bash starts");
            let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
            let started = scratch.0.join("scripts/tool.sh.started").exists();
            let read = (
                output.status.code(),
                text(output.stdout),
                text(output.stderr),
                started,
            );
            let refusal = match device {
                true => "is open as no regular file, or its copy fails",
                false => "is not an empty file of this block alone",
            };
            let lead = match device {
                true => "a kept file of",
                false => "a file made for a copy of a kept file of",
            };
            let want = match passes {
                true => (Some(0), "passed\n".to_owned(), String::new(), true),
                false => (
                    Some(1),
                    String::new(),
                    format!("{lead} {} {refusal}\n", kind.display()),
                    false,
                ),
            };
            found.push(format!("block {}, {name}: {read:?}", at + 1));
            wanted.push(format!("block {}, {name}: {want:?}", at + 1));
        }
    }
    assert_eq!(
        found, wanted,
        "the check starts on two copies that equal the kept files and hold no name under TMPDIR, \
         and the block ends ahead of the tool's start where a file made for a copy keeps a name, \
         has another mode than 600 or holds a byte, and where a kept file's name leads to a device"
    );
}
