//! [`form`] selects a code span by prefix, and [`ran`] runs commands in one `bash` and returns, for each
//! command, its exit status and merged output. The first result includes output from `setup`.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::time::{Duration, Instant};

use super::kept_listing::{bash, commands, empty, host_path, item, state};
use super::read;
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const ACTIVATION: &str = "docs/runbooks/failover/RB-activation.md";
const SHA256_OF_EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const SHA256_OF_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// `form` returns the code span of `text` that opens with `opens`. Equal spans count as one span.
///
/// # Panics
///
/// `form` panics if the backticks of `text` are unpaired, if the number of distinct spans that open with
/// `opens` differs from one, or if that span contains a line feed.
fn form(text: &str, opens: &str) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    assert_eq!(parts.len() % 2, 1, "the text's code spans are closed");
    let mut found: Vec<&str> = parts
        .iter()
        .skip(1)
        .step_by(2)
        .copied()
        .filter(|span| span.starts_with(opens))
        .collect();
    found.sort_unstable();
    found.dedup();
    let [one] = found[..] else {
        panic!("{} different code spans open with {opens:?}", found.len());
    };
    assert!(!one.contains('\n'), "{one:?} stands on more than one line");
    one.to_owned()
}

#[derive(Debug, PartialEq)]
struct Ran {
    wrote: Vec<u8>,
    status: String,
}

impl Ran {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.wrote).into_owned()
    }
}

/// `ran` runs `setup` and then each of `commands` in one `bash`, with standard error joined to standard
/// output and `words` as positional parameters, and returns a [`Ran`] for each command. The script prints
/// the byte 0x1E before and after each exit status. The first result includes output from `setup`.
///
/// # Panics
///
/// `ran` panics if [`bash`] panics or the total count of 0x1E bytes in the output differs from
/// `2 * commands.len()`.
fn ran(setup: &str, commands: &[&str], words: &[&OsStr]) -> Vec<Ran> {
    let mut script = format!("exec 2>&1\n{setup}\n");
    for command in commands {
        script.push_str(command);
        script.push_str("\nprintf '\\036%s\\036' \"$?\"\n");
    }
    let run = bash(&script, words, &host_path());
    let chunks: Vec<&[u8]> = run.stdout.split(|&byte| byte == 0x1e).collect();
    assert_eq!(
        chunks.len(),
        2 * commands.len() + 1,
        "{:?}: {}",
        run.status,
        String::from_utf8_lossy(&run.stdout)
    );
    let (pairs, _) = chunks.as_chunks::<2>();
    pairs
        .iter()
        .map(|[wrote, status]| Ran {
            wrote: wrote.to_vec(),
            status: String::from_utf8_lossy(status).into_owned(),
        })
        .collect()
}

fn first_read_of(path: &Path) -> String {
    let entry = fs::symlink_metadata(path).expect("the entry is read");
    format!(
        "{:x} {} {} {} {} {}\n",
        entry.mode(),
        entry.uid(),
        entry.nlink(),
        entry.size(),
        entry.dev(),
        entry.ino()
    )
}

fn private(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).expect("the entry is written");
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("the mode is set");
}

fn fifo(path: &Path) {
    use rustix::fs::{CWD, FileType, Mode, mknodat};
    mknodat(CWD, path, FileType::Fifo, Mode::from_raw_mode(0o600), 0).expect("the FIFO is made");
}

fn finds_no_entry(read: &Ran) -> bool {
    let text = read.text();
    read.status == "1"
        && text.starts_with("stat: ")
        && text.ends_with("No such file or directory\n")
}

const FIRST_READ: &str = "LC_ALL=C stat -c '%f %u %h %s %d %i' -- \"$dir";
const FIRST_READ_OF_KEPT: &str = "LC_ALL=C stat -c '%f %u %h %s %d %i' -- \"$kept";

#[test]
fn the_runbook_s_sequence_moves_a_stage_empty_or_not_in_a_directory_named_with_a_blank_a_line_feed_and_a_byte_outside_utf_8()
 {
    let scratch = Scratch::within(scratch_root(), "kept-sequence-move");
    let dir = scratch.0.join(OsStr::from_bytes(b"st ate\n\xffd"));
    fs::create_dir(&dir).expect("the directory is made");
    let item = item();
    let (listing, count) = commands();
    let forms = [
        form(&item, "case \"$dir\" in"),
        form(&item, "real=$("),
        listing,
        count,
        form(&item, "name=${found[0]"),
        form(&item, "kept=\"$dir/$name.legacy\""),
        form(&item, FIRST_READ),
        form(&item, "dd if=\"$dir/$name\""),
        form(&item, FIRST_READ),
        form(&item, "LC_ALL=C stat -- \"$kept\""),
        form(&item, "mv -n"),
        form(&item, "LC_ALL=C stat -- \"$dir/$name\""),
        form(&item, FIRST_READ_OF_KEPT),
        form(&item, "dd if=\"$kept\""),
        form(&item, "sync -- "),
    ];
    let forms: Vec<&str> = forms.iter().map(String::as_str).collect();
    for (record, bytes, sum) in [
        ("mappings.tmp", &b""[..], SHA256_OF_EMPTY),
        ("authority.tmp", b"abc", SHA256_OF_ABC),
    ] {
        let stage = dir.join(record);
        private(&stage, bytes);
        let line = first_read_of(&stage);
        assert!(line.starts_with("8180 "), "{line}");
        let digest = format!("{sum}  -\nexit 0\n");
        let words = [dir.as_os_str(), OsStr::new(record)];
        let steps = ran("dir=$1\npattern=$2", &forms, &words);
        let wrote: Vec<String> = steps.iter().map(Ran::text).collect();
        let status: Vec<&str> = steps.iter().map(|step| step.status.as_str()).collect();
        assert_eq!(wrote[0], "absolute\n", "{record}");
        assert_eq!(status[1], "0", "{record}: {}", wrote[1]);
        assert_eq!(wrote[2..6], ["", "0 1\n", "", ""], "{record}");
        assert_eq!(
            wrote[6..9],
            [line.clone(), digest.clone(), line.clone()],
            "{record}"
        );
        assert!(finds_no_entry(&steps[9]), "{record}: {:?}", steps[9]);
        assert_eq!((wrote[10].as_str(), status[10]), ("", "0"), "{record}");
        assert!(finds_no_entry(&steps[11]), "{record}: {:?}", steps[11]);
        assert_eq!(wrote[12..14], [line.clone(), digest], "{record}");
        assert_eq!((wrote[14].as_str(), status[14]), ("", "0"), "{record}");
        let kept = dir.join(format!("{record}.legacy"));
        assert_eq!(first_read_of(&kept), line, "{record}");
        assert_eq!(fs::read(&kept).expect("the kept entry is read"), bytes);
        let left = fs::symlink_metadata(&stage).expect_err("the staging name links nothing");
        assert_eq!(left.kind(), std::io::ErrorKind::NotFound);
    }
}

#[test]
fn the_runbook_s_first_read_opens_with_8_for_an_empty_stage_and_with_its_own_digit_for_each_other_type()
 {
    let scratch = Scratch::within(scratch_root(), "kept-sequence-types");
    let dir = state(&scratch);
    private(&dir.join("empty"), b"");
    private(&dir.join("bytes"), b"abc");
    fifo(&dir.join("fifo"));
    symlink(dir.join("bytes"), dir.join("link")).expect("the link is made");
    fs::create_dir(dir.join("directory")).expect("the directory is made");
    let first = form(&item(), FIRST_READ);
    let devices = Path::new("/dev");
    for (dir, name, digit) in [
        (dir.as_path(), "empty", '8'),
        (dir.as_path(), "bytes", '8'),
        (dir.as_path(), "fifo", '1'),
        (dir.as_path(), "link", 'a'),
        (dir.as_path(), "directory", '4'),
        (devices, "null", '2'),
    ] {
        let words = [dir.as_os_str(), OsStr::new(name)];
        let steps = ran("dir=$1\nname=$2", &[&first], &words);
        let text = steps[0].text();
        assert_eq!(steps[0].status, "0", "{name}: {text}");
        assert_eq!(text, first_read_of(&dir.join(name)), "{name}");
        assert!(text.starts_with(digit), "{name}: {text}");
    }
}

#[test]
fn the_runbook_s_digest_read_ends_at_once_on_a_fifo_with_no_writer_and_follows_no_link() {
    let scratch = Scratch::within(scratch_root(), "kept-sequence-digest");
    let dir = state(&scratch);
    private(&dir.join("bytes"), b"abc");
    fifo(&dir.join("fifo"));
    symlink(dir.join("bytes"), dir.join("link")).expect("the link is made");
    let digest = form(&item(), "dd if=\"$dir/$name\"");
    let read = |name: &str| {
        let words = [dir.as_os_str(), OsStr::new(name)];
        ran("dir=$1\nname=$2", &[&digest], &words).remove(0).text()
    };
    assert_eq!(read("bytes"), format!("{SHA256_OF_ABC}  -\nexit 0\n"));
    let began = Instant::now();
    assert_eq!(read("fifo"), format!("{SHA256_OF_EMPTY}  -\nexit 0\n"));
    let took = began.elapsed();
    assert!(took < Duration::from_secs(20), "the read took {took:?}");
    let through = read("link");
    let (error, rest) = through.split_once('\n').expect("the read prints lines");
    assert!(error.starts_with("dd: failed to open "), "{through}");
    assert_eq!(rest, format!("{SHA256_OF_EMPTY}  -\nexit 1\n"));
}

type Taker = fn(&Path);

fn entries(dir: &Path) -> Vec<Vec<u8>> {
    let mut names: Vec<Vec<u8>> = fs::read_dir(dir)
        .expect("the directory is listed")
        .map(|entry| entry.expect("the entry is read").file_name())
        .map(|name| name.as_bytes().to_vec())
        .collect();
    names.sort();
    names
}

#[test]
fn the_runbook_s_move_replaces_no_entry_and_enters_no_directory_and_the_next_name_takes_the_entry()
{
    let scratch = Scratch::within(scratch_root(), "kept-sequence-taken");
    let item = item();
    let named = "dir=$1\nname=mappings.tmp";
    let kept = form(&item, "kept=\"$dir/$name.legacy\"");
    let unused = form(&item, "LC_ALL=C stat -- \"$kept\"");
    let moved = form(&item, "mv -n");
    let next = form(&item, "kept=\"$dir/$name.2.legacy\"");
    let taken: [(&str, Taker); 3] = [
        ("file", |at| private(at, b"earlier")),
        ("directory", |at| {
            fs::create_dir(at).expect("the directory is made")
        }),
        ("link", |at| {
            let target = at.with_file_name("elsewhere");
            fs::create_dir(&target).expect("the directory is made");
            symlink(&target, at).expect("the link is made");
        }),
    ];
    for (label, take) in taken {
        let dir = scratch.0.join(label);
        fs::create_dir(&dir).expect("the directory is made");
        let stage = dir.join("mappings.tmp");
        private(&stage, b"abc");
        let line = first_read_of(&stage);
        let first = dir.join("mappings.tmp.legacy");
        take(&first);
        let before = (entries(&dir), first_read_of(&first));
        let forms = [&kept, &unused, &moved, &next, &unused, &moved];
        let forms: Vec<&str> = forms.iter().map(|form| form.as_str()).collect();
        let steps = ran(named, &forms, &[dir.as_os_str()]);
        assert_eq!(steps[1].status, "0", "{label}: {:?}", steps[1]);
        assert!(finds_no_entry(&steps[4]), "{label}: {:?}", steps[4]);
        assert_eq!(
            (steps[5].text().as_str(), steps[5].status.as_str()),
            ("", "0")
        );
        assert_eq!(first_read_of(&first), before.1, "{label}");
        let mut after = before.0.clone();
        after.retain(|name| name != b"mappings.tmp");
        after.push(b"mappings.tmp.2.legacy".to_vec());
        after.sort();
        assert_eq!(entries(&dir), after, "{label}");
        assert_eq!(
            first_read_of(&dir.join("mappings.tmp.2.legacy")),
            line,
            "{label}"
        );
        if label != "file" {
            let inside = if label == "link" {
                dir.join("elsewhere")
            } else {
                first
            };
            assert_eq!(entries(&inside), Vec::<Vec<u8>>::new(), "{label}");
        }
    }
}

#[test]
fn the_runbook_s_read_of_the_path_prints_absolute_for_a_word_that_opens_with_a_slash_alone() {
    let read = form(&item(), "case \"$dir\" in");
    for (word, printed) in [
        ("/state", "absolute\n"),
        ("/", "absolute\n"),
        ("state", "relative\n"),
        ("./state", "relative\n"),
        ("-true", "relative\n"),
        (" /state", "relative\n"),
        ("", "relative\n"),
    ] {
        let steps = ran("dir=$1", &[&read], &[OsStr::new(word)]);
        assert_eq!(
            (steps[0].text().as_str(), steps[0].status.as_str()),
            (printed, "0"),
            "{word:?}"
        );
    }
}

#[test]
fn the_runbook_s_listing_for_an_escalation_prints_each_byte_outside_printable_ascii_behind_a_backslash()
 {
    let scratch = Scratch::within(scratch_root(), "kept-sequence-shown");
    let dir = state(&scratch);
    let names: [(&[u8], &str); 6] = [
        (b"a\xffb", "a\\377b"),
        (b"a\x01b", "a\\001b"),
        (b"a\nb", "a\\nb"),
        (b"a\tb", "a\\tb"),
        (b"a b", "a\\ b"),
        (b"a\\b", "a\\\\b"),
    ];
    for (name, _) in names {
        empty(&dir.join(OsStr::from_bytes(name)));
    }
    let through = scratch.0.join("through");
    symlink(&dir, &through).expect("the link is made");
    let listing = form(&item(), "LC_ALL=C ls -l");
    for word in [&dir, &through] {
        let steps = ran("dir=$1", &[&listing], &[word.as_os_str()]);
        let text = steps[0].text();
        assert_eq!(steps[0].status, "0", "{text}");
        for (_, shown) in names {
            assert!(text.contains(&format!(" {shown}\n")), "{shown}: {text}");
        }
        assert_eq!(text.lines().count(), names.len() + 3, "{text}");
    }
}

fn rooted(command: &str, root: &Path) -> String {
    let root = root.to_str().expect("the scratch root's path is text");
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte);
    assert!(root.bytes().all(plain), "{root}");
    assert!(command.contains("/etc/systemd/"), "{command}");
    command.replace("/etc/systemd/", &format!("{root}/etc/systemd/"))
}

#[test]
fn the_runbook_s_mask_replaces_no_entry_and_its_hand_back_removes_that_link_alone() {
    let scratch = Scratch::within(scratch_root(), "kept-sequence-guard");
    let root = scratch.0.as_path();
    let system = root.join("etc/systemd/system");
    let control = root.join("etc/systemd/system.control");
    fs::create_dir_all(system.join("multi-user.target.wants")).expect("the directories are made");
    private(&system.join("taker.service"), b"[Service]\n");
    symlink("taker.service", system.join("alias.service")).expect("the link is made");
    let wanted = system.join("multi-user.target.wants/taker.service");
    symlink("../taker.service", wanted).expect("the link is made");
    let item = item();
    let take = |opens: &str| rooted(&form(&item, opens), root);
    let made = take("mkdir -p -m 0755");
    let mode = take("LC_ALL=C stat -c %f");
    let links = take("LC_ALL=C find /etc/systemd/system");
    let mask = take("ln -s");
    let synced = take("sync -f");
    let target = take("readlink -- ");
    let removed = take("rm -- ");
    let gone = take("LC_ALL=C stat -- \"/etc/systemd/system.control/$id\"");
    let forms = [
        &made, &made, &mode, &links, &mask, &mask, &links, &synced, &target, &removed, &gone,
        &links, &synced,
    ];
    let forms: Vec<&str> = forms.iter().map(|form| form.as_str()).collect();
    let steps = ran("id=taker.service", &forms, &[]);
    let wrote: Vec<String> = steps.iter().map(Ran::text).collect();
    let status: Vec<&str> = steps.iter().map(|step| step.status.as_str()).collect();
    let stood = format!(
        "{0}/alias.service -> taker.service\n{0}/multi-user.target.wants/taker.service -> ../taker.service\n",
        system.display()
    );
    let masked = format!("{}/taker.service -> /dev/null\n", control.display());
    assert_eq!(wrote[0..3], ["", "", "41ed\n"]);
    assert_eq!(status[0..3], ["0", "0", "0"]);
    assert_eq!(wrote[3], format!("{stood}exit 0\n"));
    assert_eq!((wrote[4].as_str(), status[4]), ("", "0"));
    assert!(
        wrote[5].starts_with("ln: failed to create symbolic link "),
        "{}",
        wrote[5]
    );
    assert!(wrote[5].ends_with(": File exists\n"), "{}", wrote[5]);
    assert_eq!(status[5], "1");
    assert_eq!(wrote[6], format!("{masked}{stood}exit 0\n"));
    assert_eq!((wrote[7].as_str(), status[7]), ("", "0"));
    assert_eq!((wrote[8].as_str(), status[8]), ("/dev/null\n", "0"));
    assert_eq!((wrote[9].as_str(), status[9]), ("", "0"));
    assert!(finds_no_entry(&steps[10]), "{:?}", steps[10]);
    assert_eq!(wrote[11], wrote[3]);
    assert_eq!((wrote[12].as_str(), status[12]), ("", "0"));
    assert_eq!(
        fs::read(system.join("taker.service")).expect("the unit's file is read"),
        b"[Service]\n"
    );
    fs::create_dir(control.join("held.service")).expect("the directory is made");
    let steps = ran("id=held.service", &[&mask], &[]);
    assert!(
        steps[0].text().ends_with(": File exists\n"),
        "{:?}",
        steps[0]
    );
    assert_eq!(steps[0].status, "1");
    assert_eq!(
        entries(&control.join("held.service")),
        Vec::<Vec<u8>>::new()
    );
}

#[test]
fn the_runbook_s_read_of_the_control_directory_s_file_system_prints_one_line_of_four_values_and_none_for_no_entry()
 {
    let scratch = Scratch::within(scratch_root(), "kept-sequence-mount");
    let root = scratch.0.as_path();
    let read = rooted(&form(&item(), "findmnt --nofsroot"), root);
    let steps = ran(":", &[&read], &[]);
    assert_eq!(
        (steps[0].text().as_str(), steps[0].status.as_str()),
        ("", "1")
    );
    fs::create_dir_all(root.join("etc/systemd/system.control")).expect("the directory is made");
    let steps = ran(":", &[&read], &[]);
    let text = steps[0].text();
    assert_eq!(steps[0].status, "0", "{text}");
    let lines: Vec<&str> = text.lines().collect();
    let [line] = lines[..] else {
        panic!("the read printed {} lines: {text}", lines.len());
    };
    let values: Vec<&str> = line.split_whitespace().collect();
    let [_, _, _, number] = values[..] else {
        panic!("the line holds {} values: {line}", values.len());
    };
    let (major, minor) = number
        .split_once(':')
        .expect("the device number holds a colon");
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    assert!(digits(major) && digits(minor), "{line}");
}

#[test]
fn the_runbook_s_read_of_the_mount_view_prints_this_shell_s_view_and_then_the_manager_s_where_it_reads_it()
 {
    let read = form(&item(), "readlink /proc/");
    let steps = ran(":", &[&read], &[]);
    let found = (steps[0].text(), steps[0].status.as_str());
    let view = |of: &str| fs::read_link(of).map(|view| view.display().to_string());
    let own = view("/proc/self/ns/mnt").expect("the case reads its own mount namespace");
    match view("/proc/1/ns/mnt") {
        Ok(manager) => assert_eq!(found, (format!("{own}\n{manager}\n"), "0")),
        Err(refused) if refused.kind() == std::io::ErrorKind::PermissionDenied => {
            assert_eq!(found, (format!("{own}\n"), "1"));
        }
        Err(other) => panic!("/proc/1/ns/mnt: {other}"),
    }
}

#[test]
fn the_lab_recovery_s_name_is_the_key_file_s_last_component_with_tmp_behind_it_and_a_name_of_251_bytes_leaves_no_room_for_legacy()
 {
    let scratch = Scratch::within(scratch_root(), "kept-sequence-lab");
    let dir = state(&scratch);
    let text = read(ACTIVATION);
    let opening = "The files of a lab host, which a lab build's `init` reads and writes";
    let (_, files) = text
        .split_once(opening)
        .expect("the runbook holds the lab host's files");
    let (files, _) = files
        .split_once("\n### Step 1: ")
        .expect("step 1 follows the lab host's files");
    let item = item();
    let both = |opens: &str| {
        let held = form(files, opens);
        assert_eq!(held, form(&item, opens), "{opens}");
        held
    };
    let named = form(files, "name=\"${keys");
    let kept = both("kept=\"$dir/$name.legacy\"");
    let first = both(FIRST_READ);
    both("LC_ALL=C ls -l");
    let unused = form(&item, "LC_ALL=C stat -- \"$kept\"");
    let shown = "printf '%s\\0' \"$name\"";
    let long = [b'k'; 251];
    for last in [&b"ke ys\n\xff"[..], &long[..]] {
        let staged = [last, &b".tmp"[..]].concat();
        let stage = dir.join(OsStr::from_bytes(&staged));
        private(&stage, b"");
        let keys = dir.join(OsStr::from_bytes(last));
        let forms: [&str; 5] = [&named, &kept, shown, &first, &unused];
        let steps = ran(
            "dir=$1\nkeys=$2",
            &forms,
            &[dir.as_os_str(), keys.as_os_str()],
        );
        assert_eq!(steps[2].wrote, [staged.as_slice(), &b"\0"[..]].concat());
        assert_eq!(steps[3].text(), first_read_of(&stage));
        if last.len() == long.len() {
            assert!(
                steps[4].text().ends_with(": File name too long\n"),
                "{:?}",
                steps[4]
            );
            assert_eq!(steps[4].status, "1");
        } else {
            assert!(finds_no_entry(&steps[4]), "{:?}", steps[4]);
        }
    }
    for fixed in ["host.key.tmp", "assignment.tmp"] {
        let named = form(files, &format!("name='{fixed}'"));
        let steps = ran("dir=$1", &[&named, shown, &first], &[dir.as_os_str()]);
        assert_eq!(steps[1].wrote, [fixed.as_bytes(), &b"\0"[..]].concat());
        assert!(finds_no_entry(&steps[2]), "{:?}", steps[2]);
    }
}
