//! The two commands on a workload of kind `io2-served`: `plan` gives the seven lines of the workload's
//! plan, and `dry` on that plan and the workload's tape creates a samples file that holds the three
//! phases and the closing line, the same bytes at a second run, and gives the line of the
//! file's digest behind its close alone: the digest of the file it created, whatever the
//! samples path names by then, and no line where the file's sync or its read fails. `dry`
//! refuses a plan and a tape of two workload files ahead of the samples file.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::command::{self, dried, dry, plan};
use super::readers_tests::{PLAN, edited};
use super::support_tests::{Case, Change, Rig, WORKLOAD, tape_text, written};
use super::{Admission, Client, Decided, Decision, StandIn, TURN_US};
use crate::measure::sha256;
use crate::paths::tests::Scratch;

/// Behind the close of the samples file of a run that closed, the dry run gives one line:
/// `samples_sha256`, a space, the SHA-256 of the bytes of the file it created, in 64
/// lowercase hexadecimal digits, and a line feed. A run that the driver stopped gives no line,
/// at exit 1, with the file left as the driver wrote it: a hit that differs from its key's
/// content stops the run at its failed line, and a line printed there would name a file that
/// holds no closing line. A header that the driver's writer refuses, one member's name of
/// 65,536 bytes carrying the line past that many, stops the run the same way ahead of the
/// file's first byte, with the writer's sentence behind the words of a samples file that is
/// not written whole: the file stands and holds no byte, so the run does not end at exit 2,
/// which states that no file was created. A samples path that names an entry gives no line
/// either, at exit 2.
#[test]
fn a_dry_run_gives_the_digest_line_behind_a_closed_file_and_none_behind_a_stopped_run() {
    let scratch = Scratch::new("measure-drive-digest");
    let case = Case::new();
    let closed = scratch.0.join("closed.jsonl");
    let line = dried(&mut StandIn::default(), &case.tape, &closed).expect("the run closes");
    let bytes = fs::read(&closed).expect("the samples file reads");
    let last = bytes
        .strip_suffix(b"\n")
        .and_then(|bytes| bytes.rsplit(|byte| *byte == b'\n').next());
    assert!(
        last.is_some_and(|last| last.starts_with(b"{\"closed\":")),
        "the file closed"
    );
    let digest = sha256::hex(&bytes);
    assert_eq!(line, format!("samples_sha256 {digest}\n"));
    let digits = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    assert!(digest.len() == 64 && digest.bytes().all(digits), "{digest}");

    // The first steady GET of a loaded key comes back with one bit flipped.
    let first = case.steady[0].key;
    let mut rig = Rig::get(first, 0, Change::Flip(0));
    let stopped = scratch.0.join("stopped.jsonl");
    let (status, reason) = dried(&mut rig, &case.tape, &stopped).expect_err("the run stops");
    assert_eq!(status, 1, "{reason}");
    let stop = format!("the run stopped in steady at the GET of key {first}: differs at offset 0");
    assert_eq!(reason, stop);
    let left = fs::read_to_string(&stopped).expect("the file stands as the driver wrote it");
    let last = left.lines().last().expect("a last line");
    assert!(
        last.starts_with("{\"failed\":{\"phase\":\"steady\""),
        "{last}"
    );
    // A client that breaks its interface stops the run with neither last line, and no line.
    let mut rig = Rig::put(case.load[0].key, 0, Change::To(Decision::Miss));
    let broken = scratch.0.join("broken.jsonl");
    let (status, reason) = dried(&mut rig, &case.tape, &broken).expect_err("the run stops");
    assert_eq!(status, 1, "{reason}");
    assert!(
        reason.starts_with("the client broke its interface"),
        "{reason}"
    );
    // A header past the writer's bound of a line of the client's names stops the run ahead
    // of the file's first byte.
    let mut rig = Rig::default();
    rig.member = Some("m".repeat(65_536));
    let refused = scratch.0.join("refused.jsonl");
    let (status, reason) = dried(&mut rig, &case.tape, &refused).expect_err("the run stops");
    assert_eq!(status, 1, "{reason}");
    let unwritten = "the samples file is not written whole: the header holds ";
    let bound = " bytes, and a line that holds the client's names holds at most 65536";
    assert!(
        reason.starts_with(unwritten) && reason.ends_with(bound),
        "{reason}"
    );
    assert_eq!(fs::read(&refused).expect("the file stands"), b"");

    let (status, reason) =
        dried(&mut StandIn::default(), &case.tape, &closed).expect_err("the entry stands");
    assert_eq!(status, 2, "{reason}");
    assert_eq!(fs::read(&closed).expect("the file reads"), bytes);
}

/// The bytes of the file that [`Replacing`] puts at the samples path.
const OTHER: &[u8] = b"another file\n";

/// The stand-in with one act ahead of its first turn, behind the creation of the samples file:
/// it moves the entry at `samples` to `aside` and puts a file of [`OTHER`] at `samples`.
struct Replacing {
    stand_in: StandIn,
    samples: PathBuf,
    aside: PathBuf,
}

impl Client for Replacing {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.stand_in.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.stand_in.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        if !self.aside.exists() {
            fs::rename(&self.samples, &self.aside).expect("the created file moves aside");
            fs::write(&self.samples, OTHER).expect("another file is put at the path");
        }
        self.stand_in.poll(decided);
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.stand_in.members()
    }

    fn now_us(&self) -> u64 {
        self.stand_in.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.stand_in.unix_us()
    }
}

/// The dry run's line states the digest of the file the run created, whatever entry stands at
/// the samples path by the time the digest is taken. Behind the creation of the file, ahead of
/// the client's first turn, the entry is moved aside and a file of other bytes is put at the
/// path: the line is the SHA-256 of the moved file, which holds the run to its closing line,
/// and not of the file the path names. A dry run that read the path again for its digest
/// states the other file's.
#[test]
fn the_dry_run_s_line_is_of_the_file_it_created_whatever_the_samples_path_names_by_then() {
    let scratch = Scratch::new("measure-drive-replaced");
    let case = Case::new();
    let samples = scratch.0.join("samples.jsonl");
    let aside = scratch.0.join("aside.jsonl");
    let mut client = Replacing {
        stand_in: StandIn::default(),
        samples: samples.clone(),
        aside: aside.clone(),
    };
    let line = dried(&mut client, &case.tape, &samples).expect("the run closes");
    assert_eq!(fs::read(&samples).expect("the other file reads"), OTHER);
    let created = fs::read(&aside).expect("the created file reads");
    let last = created.rsplit(|byte| *byte == b'\n').nth(1);
    assert!(
        last.is_some_and(|last| last.starts_with(b"{\"closed\":")),
        "the created file closed"
    );
    assert_eq!(line, format!("samples_sha256 {}\n", sha256::hex(&created)));
}

/// A samples file whose sync fails ends the dry run at exit 1 with no line. The sync reports a
/// write that the kernel took from the driver and the file's storage then refused, so a line
/// behind a failed sync would vouch for bytes the file may not hold. On Linux the null device
/// takes every write and has no sync: the run into it closes, and the sync's error ends it. A
/// dry run that left the sync out, or its result unread, gives the line of a file of no byte.
/// The case opens the device with no entry created, no byte cut and no link followed, and
/// holds the opened descriptor to the character device 1:3 ahead of the call: an entry of
/// another kind at that path, a regular file among them, would take the sync.
#[cfg(target_os = "linux")]
#[test]
fn a_samples_file_whose_sync_fails_ends_the_dry_run_at_exit_1_with_no_line() {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
    let case = Case::new();
    let null = PathBuf::from("/dev/null");
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let mut options = fs::File::options();
    let file = options
        .read(true)
        .write(true)
        .custom_flags(flags)
        .open(&null);
    let file = file.expect("the null device opens");
    let status = file.metadata().expect("the descriptor's status reads");
    assert!(
        status.file_type().is_char_device() && status.rdev() == libc::makedev(1, 3),
        "/dev/null is the character device 1:3"
    );
    let ended = command::dried_into(&mut StandIn::default(), &case.tape, file, &null, || ());
    let (status, reason) = ended.expect_err("the sync fails");
    assert_eq!(status, 1, "{reason}");
    let unsynced = "\"/dev/null\": the samples file is not synced: ";
    assert!(reason.starts_with(unsynced), "{reason}");
}

/// A samples file that is not read for its digest ends the dry run at exit 1 with no line. The
/// file is open for writing alone: the run into it closes and its data syncs, and the first
/// read of it fails. A dry run that took a failed read as the file's end gives the line of
/// the digest of no byte, which is the digest of no file the run wrote.
#[test]
fn a_samples_file_that_is_not_read_ends_the_dry_run_at_exit_1_with_no_line() {
    let scratch = Scratch::new("measure-drive-unread");
    let case = Case::new();
    let samples = scratch.0.join("samples.jsonl");
    let file = fs::File::options()
        .write(true)
        .create_new(true)
        .open(&samples);
    let file = file.expect("the samples file is created");
    let ended = command::dried_into(&mut StandIn::default(), &case.tape, file, &samples, || ());
    let (status, reason) = ended.expect_err("the read fails");
    assert_eq!(status, 1, "{reason}");
    let unread = format!("{samples:?}: the samples file is not read for its digest: ");
    assert!(reason.starts_with(&unread), "{reason}");
    let written = fs::read_to_string(&samples).expect("the samples file reads");
    let last = written.lines().last().expect("a last line");
    assert!(last.starts_with("{\"closed\":"), "the run closed: {last}");
}

/// What a dry run on the stand-in gives into a new samples file `name` of `scratch`, with
/// `act` on the file's path as its step between the sync and the read; with the bytes the
/// file holds behind the run, and its path.
fn dried_with(
    scratch: &Scratch,
    name: &str,
    act: impl FnOnce(&Path),
) -> (Result<String, (u8, String)>, Vec<u8>, PathBuf) {
    let path = scratch.0.join(name);
    let mut options = fs::File::options();
    let file = options.read(true).write(true).create_new(true).open(&path);
    let file = file.expect("the samples file is created");
    let stand_in = &mut StandIn::default();
    let ended = command::dried_into(stand_in, &Case::new().tape, file, &path, || act(&path));
    let held = fs::read(&path).expect("the samples file reads");
    (ended, held, path)
}

/// The reason of a dry run whose samples file at `path` is not read for its digest, for
/// `what`.
fn unread(path: &Path, what: &str) -> String {
    format!("{path:?}: the samples file is not read for its digest: {what}")
}

/// The dry run's line states the bytes the driver wrote, and the run holds the file to them
/// at its one read: its writer counts and hashes the bytes the file accepts, and the read
/// behind the sync gives the line only for those bytes. With no act between the sync and the
/// read, the line is the SHA-256 of the file's bytes by the tools crate's own digest. Where a
/// second handle writes another byte over the file's first there, the file keeps its length
/// and holds a byte the driver never wrote: the run ends at exit 1 with no line. A dry run
/// that hashed whatever its read gave states the edited file's digest at exit 0.
#[test]
fn an_edit_in_place_behind_the_last_write_gives_no_line() {
    use std::os::unix::fs::FileExt as _;
    let scratch = Scratch::new("measure-drive-edited");
    let (line, wrote, _) = dried_with(&scratch, "untouched.jsonl", |_| ());
    assert_eq!(
        line,
        Ok(format!("samples_sha256 {}\n", sha256::hex(&wrote)))
    );
    let edit = |path: &Path| {
        let second = fs::File::options().write(true).open(path);
        let written = second.expect("a second handle").write_all_at(b"[", 0);
        written.expect("the first byte is written over");
    };
    let (ended, held, path) = dried_with(&scratch, "edited.jsonl", edit);
    assert_eq!((held.len(), &held[1..]), (wrote.len(), &wrote[1..]));
    assert_ne!(held[0], wrote[0], "the edit changed the first byte");
    let other = format!(
        "the file holds other bytes than the {} the run wrote",
        wrote.len()
    );
    assert_eq!(ended, Err((1, unread(&path, &other))));
}

/// Where a second handle appends a byte to the samples file between the sync and the read,
/// the file holds every byte the driver wrote and one more: the read, which ends one byte
/// past the writer's count, shows the longer file, and the run ends at exit 1 with no line. A
/// dry run that read to whatever end the file had states the longer file's digest at exit 0.
#[test]
fn an_append_behind_the_last_write_gives_no_line() {
    use std::io::Write as _;
    let scratch = Scratch::new("measure-drive-appended");
    let append = |path: &Path| {
        let second = fs::File::options().append(true).open(path);
        let written = second.expect("a second handle").write_all(b"\n");
        written.expect("a byte is appended");
    };
    let (ended, held, path) = dried_with(&scratch, "appended.jsonl", append);
    let wrote = held.len() - 1;
    assert!(held.ends_with(b"}}\n\n"), "the closing line and the byte");
    let more = format!("the file holds more than the {wrote} bytes the run wrote");
    assert_eq!(ended, Err((1, unread(&path, &more))));
}

/// A read of the samples file that fails behind a sync that passed ends the dry run at exit 1
/// with no line and the read's own error. A regular file opened for writing alone takes the
/// driver's writes, the sync and the seek to its start, and refuses the read. A dry run that
/// took a failed read for the file's end names another reason, or prints the digest of no
/// byte.
#[cfg(target_os = "linux")]
#[test]
fn a_digest_read_that_fails_behind_a_passed_sync_gives_no_line() {
    let scratch = Scratch::new("measure-drive-unread");
    let path = scratch.0.join("unread.jsonl");
    let file = fs::File::options().write(true).create_new(true).open(&path);
    let file = file.expect("the samples file is created");
    let stand_in = &mut StandIn::default();
    let ended = command::dried_into(stand_in, &Case::new().tape, file, &path, || ());
    let refused = io::Error::from_raw_os_error(libc::EBADF).to_string();
    assert_eq!(ended, Err((1, unread(&path, &refused))));
    let held = fs::read(&path).expect("the samples file reads");
    let closed = held.rsplit(|byte| *byte == b'\n').nth(1);
    assert!(
        closed.is_some_and(|last| last.starts_with(b"{\"closed\":")),
        "the run closed the file"
    );
}

/// A text is printed whole only behind a close that reports no error: a filesystem may report
/// at a descriptor's close a write that it took and then refused. With a close that fails the
/// print gives that error, though the file holds the text, and with the crate's own close it
/// gives none. A print that left the close's result unread gives no error for either.
#[test]
fn a_text_whose_descriptor_does_not_close_is_not_printed_whole() {
    let scratch = Scratch::new("measure-drive-printed");
    let made = |name: &str| fs::File::create(scratch.0.join(name)).expect("the file is made");
    let line = "samples_sha256 0\n";
    let refused = |_: fs::File| Err(io::Error::other("refused at the close"));
    let printed = command::printed(made("refused"), line, fs::File::sync_data, refused);
    let printed = printed.map_err(|error| error.to_string());
    assert_eq!(printed, Err("refused at the close".to_owned()));
    let held = fs::read(scratch.0.join("refused")).expect("the file reads");
    assert_eq!(held, line.as_bytes());
    let close = crate::fixtures::close;
    let printed = command::printed(made("closed"), line, fs::File::sync_data, close);
    assert!(printed.is_ok(), "{printed:?}");
}

/// The words of `plan` on the fixture workload, written into `scratch`, and the plan they
/// print.
#[cfg(target_os = "linux")]
fn plan_words(scratch: &Scratch) -> (Vec<std::ffi::OsString>, String) {
    let workload = written(&scratch.0, "workload.json", WORKLOAD);
    let words = ["plan", "--workload"].map(std::ffi::OsString::from);
    let rest = [workload.into_os_string(), "--run".into(), "case".into()];
    (words.into_iter().chain(rest).collect(), PLAN.to_owned())
}

/// The command's body syncs the data of a standard output that is a regular file behind the
/// write of its text: the close of the duplicate it writes through releases no open file, so
/// the sync is the step that reports a write the file's storage refused. With a sync that
/// fails, the body ends at exit 1 and names its text, the plan, though the file holds every
/// byte of it; with the file's own sync it gives no error. A body that synced no regular file
/// gives none for either.
#[cfg(target_os = "linux")]
#[test]
fn a_regular_file_whose_sync_fails_is_not_printed_whole() {
    let scratch = Scratch::new("measure-drive-unsynced");
    let (words, plan) = plan_words(&scratch);
    let made = |name: &str| fs::File::create(scratch.0.join(name));
    let refused = |_: &fs::File| Err(io::Error::other("refused at the sync"));
    let close = crate::fixtures::close;
    let told = command::told(&words, || made("unsynced"), refused, close);
    let unsynced = "the plan is not printed whole: refused at the sync".to_owned();
    assert_eq!(told, Err((1, unsynced)));
    let held = fs::read_to_string(scratch.0.join("unsynced")).expect("the file reads");
    assert_eq!(held, plan);
    let told = command::told(&words, || made("synced"), fs::File::sync_data, close);
    assert_eq!(told, Ok(()));
    let held = fs::read_to_string(scratch.0.join("synced")).expect("the file reads");
    assert_eq!(held, plan);
}

/// A pipe takes no sync: its descriptor is no regular file, and a sync of it fails where the
/// text has been written whole. A print to the writing end of a pipe, with a sync that fails
/// wherever it is called, gives no error, and the reading end gives the text. A print that
/// synced whatever its descriptor names gives the sync's error.
#[test]
fn a_pipe_is_printed_with_no_sync() {
    use std::io::Read as _;
    use std::os::fd::OwnedFd;
    let (mut reader, writer) = io::pipe().expect("a pipe");
    let line = "samples_sha256 0\n";
    let refused = |_: &fs::File| Err(io::Error::other("a pipe was synced"));
    let out = fs::File::from(OwnedFd::from(writer));
    let printed = command::printed(out, line, refused, crate::fixtures::close);
    assert!(printed.is_ok(), "{printed:?}");
    let mut held = String::new();
    reader.read_to_string(&mut held).expect("the pipe reads");
    assert_eq!(held, line);
}

/// The command's body hands its print the closer it was given and turns that closer's
/// failure into its exit status: with a file that takes the plan and a closer that fails, the
/// body ends at exit 1 and names the plan as not printed whole. A body that handed the print
/// another closer, or read no result of it, ends at exit 0.
#[cfg(target_os = "linux")]
#[test]
fn the_entry_gives_exit_1_where_the_close_of_its_output_fails() {
    let scratch = Scratch::new("measure-drive-unclosed");
    let (words, plan) = plan_words(&scratch);
    let path = scratch.0.join("unclosed");
    let refused = |_: fs::File| Err(io::Error::other("refused at the close"));
    let told = command::told(
        &words,
        || fs::File::create(&path),
        fs::File::sync_data,
        refused,
    );
    let unclosed = "the plan is not printed whole: refused at the close".to_owned();
    assert_eq!(told, Err((1, unclosed)));
    assert_eq!(fs::read_to_string(&path).expect("the file reads"), plan);
}

/// A plan names the workload file it was made from, and the tape's header the one the tape was
/// made from. A dry run on a plan of a second workload file and the first's tape would write a
/// samples file under the first's digest with the second's concurrency and spans: it is an
/// input fault, exit 2, and creates no samples file. The second file differs from the first in
/// its concurrency alone, so every class and row of the tape fits the plan and the digest is the
/// one point that tells the two apart.
#[test]
fn a_dry_run_refuses_a_plan_and_a_tape_of_two_workload_files() {
    let scratch = Scratch::new("measure-drive-two-workloads");
    let second = WORKLOAD.replacen("\"concurrency\": 3", "\"concurrency\": 2", 1);
    let (first_digest, digest) = (
        sha256::hex(WORKLOAD.as_bytes()),
        sha256::hex(second.as_bytes()),
    );
    assert_ne!(digest, first_digest);
    let second = written(&scratch.0, "second.json", &second);
    let made = plan(&second, OsStr::new("case")).expect("the second workload gives a plan");
    let text = PLAN.replacen("concurrency 3", "concurrency 2", 1);
    let text = text.replacen(&first_digest, &digest, 1);
    assert_eq!(made.text(), text, "the concurrency and the digest differ");
    let plan = written(&scratch.0, "plan.txt", &text);
    let tape = written(&scratch.0, "tape.jsonl", &tape_text());
    let samples = scratch.0.join("samples.jsonl");
    let (status, reason) = dry(&plan, &tape, &samples).expect_err("two workload files");
    assert_eq!(status, 2, "{reason}");
    let another = format!(
        "line 1: the header names the workload digest {first_digest}, and the plan names {digest}"
    );
    assert!(reason.ends_with(&another), "{reason}");
    assert!(!samples.exists());
    // The first workload's own plan runs on the same tape.
    let own = written(&scratch.0, "own.txt", PLAN);
    let line = dry(&own, &tape, &samples).expect("the run closes");
    let bytes = fs::read(&samples).expect("the samples file reads");
    assert_eq!(line, format!("samples_sha256 {}\n", sha256::hex(&bytes)));
}

/// A tape that gives a key two classes, or a new key out of its order, is an input fault: the
/// dry run exits 2 ahead of the samples file, where a run on it would blame the cache for the
/// tape's bytes.
#[test]
fn a_dry_run_refuses_a_tape_whose_key_names_two_classes_or_whose_new_key_is_out_of_order() {
    let scratch = Scratch::new("measure-drive-keys");
    let plan = written(&scratch.0, "plan.txt", PLAN);
    let tape = tape_text();
    let other_class = |key: u64, class: u64| (key < 12).then_some((key, (class + 1) % 4));
    let skipped = |key: u64, class: u64| (key >= 12).then_some((key + 1, class));
    let repeated = |key: u64, class: u64| (key == 13).then_some((12, class));
    for (name, text) in [
        ("steady", edited(&tape, "open", other_class)),
        ("saturation", edited(&tape, "saturation", other_class)),
        ("skipped", edited(&tape, "open", skipped)),
        ("repeated", edited(&tape, "open", repeated)),
    ] {
        let tape = written(&scratch.0, &format!("{name}.jsonl"), &text);
        let samples = scratch.0.join(format!("{name}.samples"));
        let (status, reason) = dry(&plan, &tape, &samples).expect_err(name);
        assert_eq!(status, 2, "{name}: {reason}");
        assert!(!samples.exists(), "{name}");
    }
    let whole = written(&scratch.0, "whole.jsonl", &tape);
    let samples = scratch.0.join("whole.samples");
    assert!(dry(&plan, &whole, &samples).is_ok());
}

#[test]
fn plan_refuses_a_workload_whose_restart_span_is_above_its_steady_phase_in_measure_pair_s_words() {
    let scratch = Scratch::new("measure-drive-span");
    let span = "\"restart_span_s\": 2";
    assert_eq!(WORKLOAD.matches(span).count(), 1);
    for (seconds, taken) in [(1, true), (2, true), (3, false)] {
        let text = WORKLOAD.replacen(span, &format!("\"restart_span_s\": {seconds}"), 1);
        let workload = written(&scratch.0, &format!("span-{seconds}.json"), &text);
        let made = plan(&workload, OsStr::new("case"));
        let refusal = format!(
            "{workload:?}: the workload file's restart_span_s is above its steady_s, so its tape \
             would hold open rows that no steady phase reads"
        );
        match taken {
            true => assert!(made.is_ok(), "{seconds}: {made:?}"),
            false => assert_eq!(made, Err(refusal), "{seconds}"),
        }
    }
}

/// `plan` refuses a workload file above a ceiling of the raw path's plan under the file's path, as it
/// passes on a refusal of the workload reader: a span of 96 GiB and a rate of 13,901 requests a
/// second give no plan, each named by its place in the file with its value and the ceiling, and
/// the file at each ceiling, 95 GiB and 13,900 a second, gives one.
#[test]
fn plan_refuses_a_workload_file_above_a_ceiling_of_the_raw_path_s_plan() {
    let scratch = Scratch::new("measure-drive-ceilings");
    for (place, key, fixture, ceiling) in [
        ("sizes", "volume_gib", 1, 95_u64),
        ("rates", "requests_per_second", 30, 13_900),
    ] {
        let stated = format!("\"{key}\": {fixture}");
        assert_eq!(WORKLOAD.matches(&stated).count(), 1, "{stated}");
        for value in [ceiling, ceiling + 1] {
            let text = WORKLOAD.replacen(&stated, &format!("\"{key}\": {value}"), 1);
            let workload = written(&scratch.0, &format!("{key}-{value}.json"), &text);
            let made = plan(&workload, OsStr::new("case"));
            let refusal =
                format!("{workload:?}: {place}.{key}: {value} is above the ceiling of {ceiling}");
            match value > ceiling {
                false => assert!(made.is_ok(), "{key} at {value}: {made:?}"),
                true => assert_eq!(made, Err(refusal), "{key} at {value}"),
            }
        }
    }
}

#[test]
fn a_dry_run_on_a_plan_and_a_tape_of_kind_io2_closes_and_a_second_run_writes_the_same_bytes() {
    let scratch = Scratch::new("measure-drive");
    let workload = written(&scratch.0, "workload.json", WORKLOAD);
    let made = plan(&workload, OsStr::new("dry-1")).expect("the workload gives a plan");
    let seven = PLAN.replacen("run case", "run dry-1", 1);
    assert!(seven.ends_with(&format!(
        "saturation_s 1\nworkload_sha256 {}\n",
        sha256::hex(WORKLOAD.as_bytes())
    )));
    assert_eq!(made.text(), seven);
    let refused = plan(&workload, OsStr::new("Dry 1")).expect_err("a run outside the form");
    assert!(refused.starts_with("run is not 1 to 64 bytes"), "{refused}");
    let plan = written(&scratch.0, "plan.txt", &seven);
    let tape = written(&scratch.0, "tape.jsonl", &tape_text());
    let first = scratch.0.join("first.jsonl");
    let second = scratch.0.join("second.jsonl");
    // Two runs write the same bytes, so both give the one line.
    let line = dry(&plan, &tape, &first).expect("the run closes");
    assert_eq!(dry(&plan, &tape, &second), Ok(line.clone()));
    let text = fs::read_to_string(&first).expect("the samples file reads");
    assert_eq!(fs::read_to_string(&second).expect("the file reads"), text);
    assert_eq!(
        line,
        format!("samples_sha256 {}\n", sha256::hex(text.as_bytes()))
    );
    // The open asks for the mode 0644 and the umask takes from it: no bit outside it stands.
    let mode = fs::metadata(&first).expect("the samples file's entry");
    let mode = mode.permissions().mode() & 0o7777;
    assert_eq!(mode & !0o644, 0, "the samples file's mode {mode:o}");
    // The header, then each phase opened and closed in its order, then the closing line.
    let lines: Vec<&str> = text.lines().collect();
    let header = "{\"form\":2,\"kind\":\"io2-served\",\"seed\":1,\"workload_sha256\":\"";
    assert!(lines[0].starts_with(header), "{}", lines[0]);
    // The header's last member is the build's own: these cases and the command are one build.
    // Its `patches` states that the command's program linked no native install.
    let built = cfg!(debug_assertions);
    let run = format!(
        "\",\"run\":\"dry-1\",\"members\":{{\"stand_in\":1}},\"zero_unix_us\":0,\"patches\":null,\
         \"caller\":\"polling\",\"debug_assertions\":{built}}}"
    );
    assert!(lines[0].ends_with(&run), "{}", lines[0]);
    let phases: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("{\"phase\":\""))
        .map(|line| line.split_once(':').expect("a phase line").0)
        .collect();
    let expected = [
        "load\",\"begin_us\"",
        "load\",\"end_us\"",
        "steady\",\"begin_us\"",
        "steady\",\"end_us\"",
        "read_back\",\"begin_us\"",
        "read_back\",\"end_us\"",
        "saturation\",\"begin_us\"",
        "saturation\",\"end_us\"",
    ];
    assert_eq!(phases, expected);
    // The stand-in reads no port and keeps no counter: each of the eight lines states the six
    // counts as missing and no counter of the client's own, and never a 0 in a count's place.
    // The driver's thread turns the stand-in's poll, so each line states the driver's count of
    // its turns there, which is the line's stamp in turns: the stand-in's clock reads 0 at its
    // start and steps by one turn's length in each call of its poll and in no other.
    let none = ",\"counters\":[null,null,null,null,null,null],\"handle_counters\":{},";
    let bounds: Vec<&&str> = lines
        .iter()
        .filter(|line| line.starts_with("{\"phase\":"))
        .collect();
    assert_eq!(bounds.len(), 8);
    for line in bounds {
        let (stamp, counted) = line.split_once(none).expect("the counters of no client");
        let (_, stamp) = stamp.rsplit_once(':').expect("a stamp");
        let stamp: u64 = stamp.parse().expect("a whole number");
        assert_eq!(stamp % TURN_US, 0, "{line}");
        let turns = format!("\"poll_turns\":{}}}", stamp / TURN_US);
        assert_eq!(counted, turns, "{line}");
    }
    // The read-back's two lines stand next to each other, with no row between them.
    let opens = |line: &&str| line.starts_with("{\"phase\":\"read_back\",\"begin_us\":");
    let opened = lines.iter().position(opens).expect("the pair");
    let closing = "{\"phase\":\"read_back\",\"end_us\":";
    assert!(
        lines[opened + 1].starts_with(closing),
        "{}",
        lines[opened + 1]
    );
    let rows = lines.iter().filter(|line| line.starts_with('[')).count();
    assert_eq!(rows + 10, lines.len(), "every other line is a row");
    let last = lines.last().expect("a last line");
    assert!(last.starts_with("{\"closed\":{\"hits\":"), "{last}");
    // A samples path that names an entry is refused as an input fault, and the entry stays.
    let (status, reason) = dry(&plan, &tape, &first).expect_err("the entry stands");
    assert_eq!(status, 2, "{reason}");
    assert_eq!(fs::read_to_string(&first).expect("the file reads"), text);
    // A tape whose classes the plan holds no size for is an input fault, and no file is created.
    let two_classes =
        seven
            .replacen("64 123 1883 63", "64 123", 1)
            .replacen("48 48 48 0", "48 48", 1);
    let narrow = written(&scratch.0, "narrow.txt", &two_classes);
    let third = scratch.0.join("third.jsonl");
    let (status, reason) = dry(&narrow, &tape, &third).expect_err("a class with no size");
    assert_eq!(status, 2, "{reason}");
    assert!(
        reason.ends_with("a class the plan holds no size for"),
        "{reason}"
    );
    assert!(!third.exists());
}
