use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Seek};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::{
    MAPPINGS_BYTES, VOLUME_ID_BINDINGS, contents, facts, fields, fill, mapped_facts, read_closing,
    record, version,
};
use crate::fis_controller::{
    Case, Episode, Failure, Invocation, Judged, Judgment, Launch, Seam, check_manifest,
    check_operator,
};
use crate::fixtures::close;
use crate::hardware_host::Clocks;
use crate::hardware_lane::manifest_path;
use crate::host_stop::{Delivered, Disk, Interrupted, Record};
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::Scratch;
use crate::rust_text::code;
use crate::text::Text;

fn scratch() -> PathBuf {
    let parent = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    crate::temp_dir::make_temp_dir("fis-mappings-tests-", &parent).expect("a scratch directory")
}

fn failing(file: fs::File) -> io::Result<()> {
    close(file)?;
    Err(io::Error::from_raw_os_error(libc::EIO))
}

#[test]
fn an_interrupted_metadata_read_of_the_mappings_file_is_tried_again() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    let line = b"nvme.volume=vol-0123456789abcdef0\n";
    fs::write(&path, line).expect("the mappings file is written");
    for (errno, read) in [(libc::EINTR, true), (libc::EIO, false)] {
        let mut asked = 0;
        let twice = |file: &fs::File| {
            asked += 1;
            if asked <= 2 {
                return Err(io::Error::from_raw_os_error(errno));
            }
            file.metadata()
        };
        let got = read_closing(&path, twice, close).map_err(|error| error.to_string());
        if read {
            assert_eq!(got, Ok(line.to_vec()));
            assert_eq!(
                asked, 4,
                "the third metadata read answers ahead of the read and the fourth behind it"
            );
        } else {
            assert_eq!(got, Err("[Errno 5] Input/output error".to_owned()));
            assert_eq!(asked, 1, "another error ends the read");
        }
    }
    let mut asked = 0;
    let once = |file: &fs::File| {
        asked += 1;
        if asked == 1 {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        file.metadata()
    };
    let refused = read_closing(&path, once, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    assert_eq!(
        asked, 3,
        "one retry ahead of the read and one read behind it"
    );
    for (errno, read) in [(libc::EINTR, true), (libc::EIO, false)] {
        let mut asked = 0;
        let late = |file: &fs::File| {
            asked += 1;
            if asked == 2 {
                return Err(io::Error::from_raw_os_error(errno));
            }
            file.metadata()
        };
        let got = read_closing(&path, late, close).map_err(|error| error.to_string());
        if read {
            assert_eq!(got, Ok(line.to_vec()));
            assert_eq!(asked, 3, "the metadata read behind the read is tried again");
        } else {
            assert_eq!(got, Err("[Errno 5] Input/output error".to_owned()));
            assert_eq!(asked, 2, "another error behind the read ends it");
        }
    }
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

fn placed(file: &fs::File, asked: usize, read: usize) -> io::Result<()> {
    let mut file = file;
    let expected = if asked == 1 { 0 } else { read };
    assert_eq!(
        file.stream_position()?,
        u64::try_from(expected).expect("a length fits 64 bits"),
        "the descriptor's offset at metadata check {asked}"
    );
    Ok(())
}

/// `read_closing` checks the open descriptor's metadata before and after reading the bytes.
/// `read_closing` returns an error if the file size, modification time or change time differs
/// between the two checks. The descriptor's offset shows that the first check precedes the read
/// and the second follows it. When size, change time, and whole modification-time seconds match,
/// `read_closing` rejects a rewrite if the modification-time nanoseconds differ. When size and
/// modification time match, `read_closing` rejects a rewrite if the change time differs.
/// An attempt isolates its arm's member when the two checks differ in that member alone, with equal
/// `ctime()` and `ctime_nsec()`. A `ctime` change can trigger refusal even if `version` ignores the
/// field the arm changes.
#[test]
fn a_mappings_file_rewritten_in_place_under_the_read_is_refused() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    let local = [EBS, b"nvme.kind=nvme\n"].concat();
    let changed = Err(format!(
        "[Errno 16] changed while it was read: {}",
        crate::text::Text::from_os(path.as_os_str()).repr()
    ));
    fs::write(&path, EBS).expect("the mappings file is written");
    let mut asked = 0;
    let ahead = |file: &fs::File| {
        asked += 1;
        placed(file, asked, local.len())?;
        let read = file.metadata();
        if asked == 1 {
            fs::write(&path, &local).expect("the mappings file is rewritten in place");
        }
        read
    };
    let got = read_closing(&path, ahead, close).map_err(|error| error.to_string());
    assert_eq!(got, changed, "a longer version ahead of the bytes' read");
    assert_eq!(asked, 2);
    fs::write(&path, EBS).expect("the mappings file is written");
    let mut asked = 0;
    let behind = |file: &fs::File| {
        asked += 1;
        placed(file, asked, EBS.len())?;
        if asked == 2 {
            fs::write(&path, &EBS[1..]).expect("the mappings file is rewritten in place");
        }
        file.metadata()
    };
    let got = read_closing(&path, behind, close).map_err(|error| error.to_string());
    assert_eq!(got, changed, "a shorter version behind the bytes' read");
    assert_eq!(asked, 2);
    fs::write(&path, EBS).expect("the mappings file is written");
    let mut asked = 0;
    let touched = |file: &fs::File| {
        asked += 1;
        placed(file, asked, EBS.len())?;
        if asked == 2 {
            let earlier = file.metadata()?.modified()? - std::time::Duration::from_secs(60);
            let writer = fs::OpenOptions::new().write(true).open(&path)?;
            writer.set_modified(earlier)?;
        }
        file.metadata()
    };
    let got = read_closing(&path, touched, close).map_err(|error| error.to_string());
    assert_eq!(
        got, changed,
        "the same size under another modification time"
    );
    assert_eq!(asked, 2);
    let whole = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let shorter = u64::try_from(EBS.len() - 1).expect("a length fits 64 bits");
    for (arm, expected, shorten, offset) in [
        ("size", [true, false, false], true, Duration::ZERO),
        (
            "seconds",
            [false, true, false],
            false,
            Duration::from_secs(1),
        ),
        (
            "nanoseconds",
            [false, false, true],
            false,
            Duration::from_millis(500),
        ),
    ] {
        let mut isolated = false;
        for _ in 0..64 {
            fs::write(&path, EBS).expect("the mappings file is written");
            let mut asked = 0;
            let mut checks = Vec::new();
            let one = |file: &fs::File| {
                asked += 1;
                placed(file, asked, EBS.len())?;
                let writer = fs::OpenOptions::new().write(true).open(&path)?;
                if asked > 1 && shorten {
                    writer.set_len(shorter)?;
                }
                writer.set_modified(whole + if asked == 1 { Duration::ZERO } else { offset })?;
                let seen = file.metadata()?;
                checks.push(seen.clone());
                Ok(seen)
            };
            let got = read_closing(&path, one, close).map_err(|error| error.to_string());
            assert_eq!(got, changed, "the {arm} arm: one member changed");
            let [first, second] = checks.as_slice() else {
                panic!("the read makes two metadata checks");
            };
            assert_eq!(
                [
                    second.len() != first.len(),
                    second.mtime() != first.mtime(),
                    second.mtime_nsec() != first.mtime_nsec(),
                ],
                expected,
                "the {arm} arm changes its member alone of the size and the modification time"
            );
            let (was, now) = (version(first), version(second));
            assert_eq!(
                [now.0 != was.0, now.1 != was.1, now.2 != was.2],
                expected,
                "the {arm} arm: `version` holds the member the arm changes"
            );
            if (second.ctime(), second.ctime_nsec()) == (first.ctime(), first.ctime_nsec()) {
                isolated = true;
                break;
            }
        }
        if !isolated {
            eprintln!("the {arm} arm isolated its member in none of 64 attempts");
        }
    }
    fs::write(&path, EBS).expect("the mappings file is written");
    let local = String::from_utf8_lossy(EBS)
        .replace("1d0f:8061", "1d0f:cd01")
        .into_bytes();
    assert_eq!(local.len(), EBS.len());
    let mut asked = 0;
    let restored = |file: &fs::File| {
        asked += 1;
        placed(file, asked, EBS.len())?;
        if asked == 2 {
            let first = file.metadata()?;
            fs::write(&path, &local)?;
            let writer = fs::OpenOptions::new().write(true).open(&path)?;
            let limit = Instant::now() + Duration::from_secs(10);
            loop {
                writer.set_modified(first.modified()?)?;
                let now = file.metadata()?;
                assert_eq!(
                    (now.len(), now.mtime(), now.mtime_nsec()),
                    (first.len(), first.mtime(), first.mtime_nsec()),
                    "the rewrite keeps the size and the modification time"
                );
                if (now.ctime(), now.ctime_nsec()) != (first.ctime(), first.ctime_nsec()) {
                    break;
                }
                assert!(
                    Instant::now() < limit,
                    "the change time moves within ten seconds of the first write"
                );
                thread::sleep(Duration::from_millis(1));
            }
        }
        file.metadata()
    };
    let got = read_closing(&path, restored, close).map_err(|error| error.to_string());
    assert_eq!(
        got, changed,
        "the same size and modification time under another change time"
    );
    assert_eq!(asked, 2);
    assert_eq!(
        fs::read(&path).expect("the mappings file reads"),
        local,
        "the refused read left the rewritten bytes"
    );
    fs::write(&path, EBS).expect("the mappings file is written");
    let read = read_closing(&path, fs::File::metadata, close).expect("an unchanged file reads");
    assert_eq!(read, EBS);
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

#[test]
fn the_version_of_a_file_holds_its_change_time() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, EBS).expect("the mappings file is written");
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the mappings file opens for writing")
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .expect("the mappings file's modification time is set");
    let seen = fs::metadata(&path).expect("the mappings file's metadata reads");
    assert_ne!(
        seen.ctime(),
        0,
        "the file's change time is behind the Epoch"
    );
    assert_ne!(
        seen.mtime(),
        seen.ctime(),
        "the modification time and the change time differ in their seconds"
    );
    assert_ne!(
        seen.mtime_nsec(),
        seen.ctime_nsec(),
        "the modification time and the change time differ in their nanoseconds"
    );
    let held = version(&seen);
    assert_eq!((held.3, held.4), (seen.ctime(), seen.ctime_nsec()));
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

#[test]
fn a_failed_close_of_the_mappings_file_takes_the_place_of_its_read() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, b"nvme.volume=vol-0123456789abcdef0\n").expect("the mappings file is written");
    let refused = read_closing(&path, fs::File::metadata, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    let read = read_closing(&path, fs::File::metadata, close).expect("the close succeeds");
    assert_eq!(read, b"nvme.volume=vol-0123456789abcdef0\n");
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

#[test]
fn a_failed_close_takes_the_place_of_a_refused_file_type() {
    let scratch = scratch();
    let refused = read_closing(&scratch, fs::File::metadata, failing).expect_err("the close fails");
    assert_eq!(refused.to_string(), "[Errno 5] Input/output error");
    let directory = read_closing(&scratch, fs::File::metadata, close)
        .expect_err("a directory is no regular file");
    assert!(
        directory.to_string().contains("not a regular file"),
        "{directory}"
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

struct Chunks(Vec<Vec<u8>>);

/// `Passes` advances to the next byte sequence on each seek to offset 0.
/// Both metadata checks read `file`, a regular file.
/// With `error = Some((pass, errno))`, the first read past the end of `passes[pass]` fails with
/// `errno`.
struct Passes {
    file: fs::File,
    passes: Vec<Vec<u8>>,
    pass: usize,
    at: usize,
    error: Option<(usize, i32)>,
}

impl io::Read for Passes {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = self
            .passes
            .get(self.pass)
            .map_or(&[][..], |bytes| &bytes[self.at..]);
        let length = rest.len().min(buffer.len());
        if let (0, Some((pass, error))) = (length, self.error)
            && pass == self.pass
        {
            return Err(io::Error::from_raw_os_error(error));
        }
        buffer[..length].copy_from_slice(&rest[..length]);
        self.at += length;
        Ok(length)
    }
}

impl io::Seek for Passes {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        assert_eq!(to, io::SeekFrom::Start(0));
        self.pass += 1;
        self.at = 0;
        Ok(0)
    }
}

fn read_passes(path: &Path, passes: &[&[u8]]) -> Result<Vec<u8>, String> {
    read_source(path, passes, None)
}

fn read_source(
    path: &Path,
    passes: &[&[u8]],
    error: Option<(usize, i32)>,
) -> Result<Vec<u8>, String> {
    let mut source = Passes {
        file: fs::File::open(path).expect("the mappings file opens"),
        passes: passes.iter().map(|bytes| bytes.to_vec()).collect(),
        pass: 0,
        at: 0,
        error,
    };
    contents(&mut source, path, |source: &Passes| source.file.metadata())
        .map_err(|error| error.to_string())
}

/// `contents` returns the bytes only when a second read from offset 0 gives the same bytes.
/// Both metadata checks report the same values, so the differing bytes cause each refusal.
#[test]
fn two_reads_that_differ_under_equal_metadata_are_refused() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, EBS).expect("the mappings file is written");
    let changed = Err(format!(
        "[Errno 16] changed while it was read: {}",
        crate::text::Text::from_os(path.as_os_str()).repr()
    ));
    let local = String::from_utf8_lossy(EBS)
        .replace("1d0f:8061", "1d0f:cd01")
        .into_bytes();
    assert_eq!(local.len(), EBS.len());
    let longer = [EBS, b"x"].concat();
    assert_eq!(read_passes(&path, &[EBS, EBS]), Ok(EBS.to_vec()));
    assert_eq!(
        read_passes(&path, &[&local, EBS]),
        changed,
        "a byte differs"
    );
    assert_eq!(
        read_passes(&path, &[EBS, &local]),
        changed,
        "a byte differs"
    );
    assert_eq!(
        read_passes(&path, &[EBS, &EBS[..EBS.len() - 1]]),
        changed,
        "the second read is shorter"
    );
    assert_eq!(
        read_passes(&path, &[EBS, &longer]),
        changed,
        "the second read is longer"
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

/// The launch's facts are of bytes that two passes over the descriptor gave alike. `contents` is
/// the read that `mapped_facts` makes of its descriptor, and the record rule and `facts` are what
/// it makes of the bytes. Two eligible records that differ in one byte, each of exactly the size
/// both metadata reads report, give no bytes and so no facts, in either order. The same record at
/// both passes gives facts with the contract's volume, and `mapped_facts` gives those facts for
/// the file itself.
#[test]
fn two_passes_that_differ_give_no_facts() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, EBS).expect("the mappings file is written");
    let other = String::from_utf8_lossy(EBS)
        .replace("format=4", "format=5")
        .into_bytes();
    assert_eq!(other.len(), EBS.len(), "each record is of the file's size");
    for eligible in [EBS, other.as_slice()] {
        assert_eq!(
            record(eligible).map(|volume| volume.to_string()),
            Ok(VOLUME.to_owned()),
            "each record is eligible"
        );
    }
    let facts_of = |passes: &[&[u8]]| -> Result<Object, String> {
        let data = read_passes(&path, passes)?;
        record(&data).map_err(|refused| refused.to_string())?;
        Ok(facts(path.as_os_str(), &data))
    };
    let changed = Err(format!(
        "[Errno 16] changed while it was read: {}",
        Text::from_os(path.as_os_str()).repr()
    ));
    assert_eq!(
        facts_of(&[EBS, &other]),
        changed,
        "the second pass differs in one byte"
    );
    assert_eq!(
        facts_of(&[&other, EBS]),
        changed,
        "the first pass differs in one byte"
    );
    let given = facts_of(&[EBS, EBS]).expect("equal passes give facts");
    assert_eq!(
        given.get("volume"),
        Some(&Value::String(Text::from(VOLUME))),
        "the facts of equal passes name the record's volume"
    );
    assert_eq!(
        mapped_facts(Some(path.as_os_str())).map_err(|refused| refused.to_string()),
        Ok(given),
        "the launch's reader gives the facts of the file's own bytes"
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

/// The launch's reader opens the mappings file once, so the read's refusals, the record rule and
/// the facts are of the bytes one descriptor gave. Across the call of `mapped_facts` that gives
/// the facts, the watch of the scratch directory counts one open of the prepared file by the
/// test process: the count the rule states. A reader that checks the file it opens first and
/// takes its facts from a second open of the path makes two. The count is the one
/// `Opens::counted` gives, with the limits its doc states: it is the test process's opens where
/// no other process opens the file while the case runs, and an open by another process can stand
/// as one event between two drains of the watch and move the count by one.
///
/// The watch counts the opens of the test process alone, and the case holds that sentence to one
/// input: ahead of the reader's call another process opens the prepared file once and ends, so its
/// open stands in the watch's queue and in its group ahead of the count's first read, and the
/// count is still one. A watch that counts the opens of every process counts two. The input is one
/// open that has ended; opens by another process beside the reader's call are the limit above.
#[test]
fn the_launch_s_reader_opens_the_mappings_file_once() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, EBS).expect("the mappings file is written");
    let mut opens = Opens::own(&scratch);
    let other = std::process::Command::new("cat")
        .arg(&path)
        .stdout(std::process::Stdio::null())
        .status();
    assert!(
        other.is_ok_and(|status| status.success()),
        "premise: another process opens the prepared file and ends"
    );
    mapped_facts(Some(path.as_os_str())).expect("the record is eligible and gives facts");
    assert_eq!(
        opens.counted().get("mappings"),
        Some(&1),
        "the launch's reader opens the file once"
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

/// The plane of a run that ends ahead of its readiness. It answers one describe, with the
/// contract's volume as an eligible target, and keeps that call's words. While it answers, it
/// renames the staged record over the mappings file, as a writer publishes a whole file. It
/// hands out one case, which has ended, and reads a clock that stands still.
#[derive(Default)]
struct Early {
    calls: Vec<Vec<OsString>>,
    /// The staged record and the mappings file it takes the place of during the describe.
    publish: Option<(PathBuf, PathBuf)>,
    starts: usize,
}

/// A case that has ended with 0.
struct Over;

impl Clocks for Early {
    fn monotonic_ns(&self) -> io::Result<u64> {
        Ok(1_000_000_000_000)
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, _: &mut Record<'_>, _: Duration) -> Result<(), Interrupted> {
        unreachable!("a case that has ended leaves the readiness wait ahead of its first sleep")
    }
}

impl Case for Over {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        Ok(Some(0))
    }

    fn wait(&mut self, _: &mut Record<'_>, _: Duration) -> Result<Option<i32>, Failure> {
        unreachable!("the run asks an ended case for its end alone")
    }

    fn terminate(&mut self) -> io::Result<()> {
        unreachable!("the run asks an ended case for its end alone")
    }

    fn kill(&mut self, _: &mut Record<'_>) -> Result<i32, Failure> {
        unreachable!("the run asks an ended case for its end alone")
    }
}

impl Seam for Early {
    type Clocks = Self;
    type Case = Over;

    fn call(
        &mut self,
        _: &mut Record<'_>,
        words: &[OsString],
        _: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        assert!(self.calls.is_empty(), "a second call: {words:?}");
        self.calls.push(words.to_vec());
        if let Some((staged, mappings)) = self.publish.take() {
            fs::rename(staged, mappings).expect("the staged record is published");
        }
        let described = format!(
            r#"{{"Volumes": [{{"VolumeId": "{VOLUME}", "VolumeType": "gp3",
                "Tags": [{{"Key": "disposable", "Value": "true"}}],
                "Attachments": [{{"InstanceId": "i-1", "State": "attached"}}]}}]}}"#
        );
        Ok(Some(json::parse(&described).expect("the reply parses")))
    }

    fn clocks(&mut self) -> &mut Self {
        self
    }

    fn start(&mut self, _: &Launch<'_>) -> io::Result<Over> {
        self.starts += 1;
        Ok(Over)
    }

    fn judge(&mut self, _: &mut Record<'_>, _: &Judgment<'_>) -> Result<Judged, Interrupted> {
        unreachable!("the run asks for no judgment")
    }
}

/// The count of opens and the freshness of the launch's facts, on one run. The mappings file
/// holds an eligible record, and another eligible record of the contract's volume, which
/// differs in its `nvme.bdf` alone, is staged beside it. The episode's one describe, whose
/// words the case holds, names an eligible target, and the staged record takes the file's place
/// by a rename while that call is answered; the case has ended ahead of its readiness. The run
/// opens the mappings file twice, for the first target check's read and for the launch's, and
/// the launch identity holds the published record's digest, the SHA-256 that `sha256sum` prints
/// for the record written out here, and its one function.
///
/// A launch that takes the facts it stores from a further read of the path makes three opens,
/// also one that opens again only where it meets a record other than the one the check read,
/// which makes two opens over a file that stays as it is. The count of [`mapped_facts`] alone
/// does not see the launch.
///
/// The scratch directory is the checked helper's, so a temporary directory whose path holds a
/// colon, or one that others can write with no sticky bit, is refused ahead of the `git` the
/// launch starts from a directory of that scratch on its `PATH`; that `git` is a link to
/// `/usr/bin/echo`. The watch stands on a directory that holds the two records and nothing
/// else, each with a watch of its own, and the count is the one `Opens::counted` gives for the
/// test process, with the limits the case of [`mapped_facts`] names.
#[test]
fn a_run_over_a_record_published_during_its_describe_opens_the_file_twice_and_stores_its_facts() {
    let own = "format=4\nnvme.volume=vol-0123456789abcdef0\nnvme.bdf=0000:00:1f.0\n\
               nvme.kind=ebs\nnvme.pci=1d0f:8061\n";
    let published = "format=4\nnvme.volume=vol-0123456789abcdef0\nnvme.bdf=0000:00:1e.0\n\
                     nvme.kind=ebs\nnvme.pci=1d0f:8061\n";
    let digest = "2bc509523fa68b38e5f1bf2c4c406a1573561a43e102243bdeefb19ccaf54a06";
    let scratch = Scratch::new("fis-mappings-run");
    let (held, bin) = (scratch.0.join("held"), scratch.0.join("bin"));
    fs::create_dir(&held).expect("the watched directory is made");
    fs::create_dir(&bin).expect("the directory of the stand-in git is made");
    std::os::unix::fs::symlink("/usr/bin/echo", bin.join("git")).expect("the git is linked");
    let (path, staged) = (held.join("mappings"), held.join("mappings.staged"));
    fs::write(&path, own).expect("the mappings file is written");
    fs::write(&staged, published).expect("the other record is staged");
    let top = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves");
    let profiles = fs::read_to_string(top.join("scripts/fis-profiles.json"))
        .map(|text| json::parse(&text).expect("the profiles parse"))
        .expect("the profiles read");
    let manifest = check_manifest(&profiles).expect("the checked-in profiles are admitted");
    let contract = json::parse(&format!(
        r#"{{"account": "111122223333", "region": "us-east-1", "role_arn": "arn:aws:iam::1:role/fis",
            "volumes": ["{VOLUME}"], "attachments": {{"{VOLUME}": ["i-1"]}},
            "effect_timeout_seconds": 2, "stop_alarms": []}}"#
    ))
    .expect("the contract parses");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let (observer, artifacts, custody) = (
        scratch.0.join("observer").into_os_string(),
        scratch.0.join("artifacts").into_os_string(),
        scratch.0.join("custody").into_os_string(),
    );
    let hardware = manifest_path(&top);
    let lane = Text::from("true");
    let environ = vec![
        (OsString::from("PATH"), bin.into_os_string()),
        (
            OsString::from("KESTRIKE_MAPPINGS"),
            path.clone().into_os_string(),
        ),
    ];
    let invocation = Invocation {
        episode: "unit".as_ref(),
        observer: &observer,
        artifacts: &artifacts,
        custody: &custody,
        hardware_manifest: &hardware,
        lane: &lane,
        aws_seconds: 10.0,
        poll: 0.02,
        top: &top,
        environ: &environ,
        reservation: None,
        profiles_sha256: None,
    };
    let name = Text::from("fis-read-latency");
    let mut episode: Episode<'_, Over> =
        Episode::new(&Disk, invocation, manifest, &name, &operator).expect("the episode is built");
    let mut plane = Early {
        publish: Some((staged, path)),
        ..Early::default()
    };
    let quiet = Delivered::new();
    let mut record = Record::new(&quiet);
    let mut opens = Opens::own(&held);
    let ran = episode.run(&mut plane, &Disk, &mut record);
    let counted = opens.counted();
    assert!(ran.is_ok(), "the run ends with no error: {ran:?}");
    let describe = [
        "ec2",
        "describe-volumes",
        "--volume-ids",
        VOLUME,
        "--region",
        "us-east-1",
        "--output",
        "json",
    ];
    assert_eq!(
        plane.calls,
        [describe.map(OsString::from).to_vec()],
        "the one call is the first target check's describe"
    );
    assert_eq!(plane.starts, 1, "the case's one start");
    assert_eq!(
        episode.section().get("first_failure"),
        Some(&Value::String(Text::from(
            "the case ended or stalled before its readiness"
        ))),
        "the run ends at the readiness wait"
    );
    let Some(Value::Object(identity)) = episode.launch_identity() else {
        panic!("the launch stored its identity");
    };
    let Some(Value::Object(facts)) = identity.get("mappings") else {
        panic!("the identity holds the file's facts: {identity:?}");
    };
    assert_eq!(
        (facts.get("sha256"), facts.get("functions")),
        (
            Some(&Value::String(Text::from(digest))),
            Some(&Value::Array(vec![Value::String(Text::from(
                "0000:00:1e.0"
            ))])),
        ),
        "the identity holds the digest and the function of the published record"
    );
    assert_eq!(
        counted.get("mappings"),
        Some(&2),
        "the first target check and the launch each open the file once"
    );
}

/// `contents` propagates `EIO` from either pass even after that pass has supplied a complete
/// eligible record.
#[test]
fn a_failed_read_behind_an_eligible_record_is_the_read_s_error() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    fs::write(&path, EBS).expect("the mappings file is written");
    assert!(record(EBS).is_ok(), "the bytes are an eligible record");
    assert_eq!(read_source(&path, &[EBS, EBS], None), Ok(EBS.to_vec()));
    for (pass, read) in [(0, "first"), (1, "second")] {
        assert_eq!(
            read_source(&path, &[EBS, EBS], Some((pass, libc::EIO))),
            Err("[Errno 5] Input/output error".to_owned()),
            "the {read} read fails behind the record's last byte"
        );
    }
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

/// `contents` refuses a read that ends before the size both metadata checks report, counted up
/// to one byte past `MAPPINGS_BYTES`. Both reads return the same bytes, so each refusal comes
/// from the count.
#[test]
fn a_read_that_ends_ahead_of_the_reported_size_is_refused() {
    let scratch = scratch();
    let path = scratch.join("mappings");
    let length = MAPPINGS_BYTES + 2;
    crate::hit_gate::test_support::fitting(&path, length);
    fs::write(&path, EBS).expect("the mappings file is written");
    let changed = Err(format!(
        "[Errno 16] changed while it was read: {}",
        crate::text::Text::from_os(path.as_os_str()).repr()
    ));
    let prefix = &EBS[..EBS.len() - 1];
    assert_eq!(read_passes(&path, &[EBS, EBS]), Ok(EBS.to_vec()));
    assert_eq!(
        read_passes(&path, &[prefix, prefix]),
        changed,
        "one byte short"
    );
    assert_eq!(read_passes(&path, &[b"", b""]), changed, "no byte read");
    let large = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the mappings file opens");
    crate::hit_gate::test_support::sparse(
        &large,
        u64::try_from(length).expect("a length fits 64 bits"),
    );
    let whole = vec![b'x'; MAPPINGS_BYTES + 1];
    assert_eq!(
        read_passes(&path, &[&whole, &whole]).map(|read| read.len()),
        Ok(MAPPINGS_BYTES + 1),
        "a larger file reads to one byte past the bound"
    );
    assert_eq!(
        read_passes(&path, &[&whole[1..], &whole[1..]]),
        changed,
        "one byte short of the bound's extra byte"
    );
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

impl io::Read for Chunks {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(chunk) = self.0.first_mut() else {
            return Ok(0);
        };
        if chunk.is_empty() {
            self.0.remove(0);
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        let length = chunk.len().min(buffer.len());
        buffer[..length].copy_from_slice(&chunk[..length]);
        chunk.drain(..length);
        if chunk.is_empty() {
            self.0.remove(0);
        }
        Ok(length)
    }
}

const EBS: &[u8] =
    b"format=4\nnvme.volume=vol-0123456789abcdef0\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n";

/// The volume of [`EBS`] and of the target check's rows.
const VOLUME: &str = "vol-0123456789abcdef0";

/// [`fields`] ends a line at LF and at CRLF alone. For each of the nine other line boundaries, a
/// value that holds the boundary and the text `nvme.volume=W` behind it is one field with its whole
/// value, and the CRLF behind that value ends the line and leaves no CR in it.
#[test]
fn every_other_line_boundary_stays_inside_its_field() {
    for boundary in [
        '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
    ] {
        let value = format!("x{boundary}nvme.volume=W");
        let text = format!("wc.patch={value}\r\nnvme.volume=V\n");
        assert_eq!(
            fields(&text).collect::<Vec<_>>(),
            [("wc.patch", value.as_str()), ("nvme.volume", "V")],
            "U+{:04X}",
            u32::from(boundary)
        );
    }
}

/// The rows of the fault controller's cases. A `validate` row holds the target check's answer in
/// `want`, and some of those rows hold a mappings text.
const ROWS: &str = include_str!("../../tests/fis_controller/rows.json");

/// The check's record rule and the launch identity's facts take one volume from every `validate`
/// row that holds a mappings text. The row's `want` says which: an eligible row maps the
/// contract's volume; a row refused as `unexpected targets` maps the string its `mapped` member
/// records, which was worked by hand from the row's text and the rule [`fields`] states, and which
/// is not the contract's volume; every other refusal is the record rule's own sentence, and such
/// a record gives the launch no facts. The rule's volume and the facts' `volume` are each
/// compared with the recorded string, neither with the other.
#[test]
fn the_check_and_the_facts_take_one_volume_from_every_row() {
    let Ok(Value::Array(rows)) = json::parse(ROWS) else {
        panic!("the rows are a JSON array");
    };
    let text = |value: Option<&Value>| match value {
        Some(Value::String(text)) => Some(text.to_str().expect("a row's text is UTF-8").to_owned()),
        _ => None,
    };
    let (mut eligible, mut unexpected, mut refused) = (0, 0, 0);
    for (at, row) in rows.iter().enumerate() {
        let Value::Object(row) = row else {
            panic!("row {at} is an object");
        };
        if text(row.get("fn")).as_deref() != Some("validate") {
            continue;
        }
        let Some(mappings) = text(row.get("mappings")) else {
            continue;
        };
        if ["<unset>", "<absent>"].contains(&mappings.as_str()) {
            continue;
        }
        let Some(Value::Object(want)) = row.get("want") else {
            panic!("row {at} holds its value");
        };
        let checked = record(mappings.as_bytes())
            .map(|volume| volume.to_string())
            .map_err(|refusal| refusal.to_string());
        let (answer, sentence) = (text(want.get("answer")), text(want.get("sentence")));
        let mapped = match (answer.as_deref(), sentence.as_deref()) {
            (Some("eligible"), None) => {
                eligible += 1;
                VOLUME.to_owned()
            }
            (Some("refused"), Some("unexpected targets ['vol-0123456789abcdef0']")) => {
                unexpected += 1;
                let mapped = text(row.get("mapped"))
                    .unwrap_or_else(|| panic!("row {at} records the string it maps"));
                assert_ne!(
                    mapped, VOLUME,
                    "row {at}: the contract holds another volume"
                );
                mapped
            }
            (Some("refused"), Some(sentence)) if sentence.starts_with("the mappings record ") => {
                refused += 1;
                assert_eq!(
                    checked,
                    Err(sentence.to_owned()),
                    "row {at}: the record rule's refusal"
                );
                continue;
            }
            other => panic!("row {at}: {other:?} is no answer for a mappings text"),
        };
        assert_eq!(
            checked,
            Ok(mapped.clone()),
            "row {at}: the record rule's volume"
        );
        assert_eq!(
            facts(OsStr::new("mappings"), mappings.as_bytes()).get("volume"),
            Some(&Value::String(Text::from(mapped.as_str()))),
            "row {at}: the facts' volume"
        );
    }
    assert_eq!(
        (eligible, unexpected, refused),
        (15, 12, 28),
        "the rows that map the contract's volume, another string and no volume the rule passes"
    );
}

#[test]
fn a_record_split_across_short_reads_is_judged_whole() {
    let split = EBS.len() / 2;
    let mut reader = Chunks(vec![
        EBS[..split].to_vec(),
        Vec::new(),
        EBS[split..].to_vec(),
    ]);
    let data = fill(&mut reader).expect("the chunks read");
    assert_eq!(data, EBS);
    assert_eq!(
        record(&data).map(|volume| volume.to_string()),
        Ok("vol-0123456789abcdef0".to_owned())
    );
    let mut reader = Chunks(vec![EBS.to_vec(), b"nvme.kind=nvme\n".to_vec()]);
    let data = fill(&mut reader).expect("the chunks read");
    assert_eq!(
        record(&data).map_err(|refused| refused.to_string()),
        Err(
            "the mappings record kind ['ebs', 'nvme'] on ['1d0f:8061'], which is no EBS volume"
                .to_owned()
        )
    );
    let mut reader = Chunks(vec![EBS.to_vec(), b"nvme.pci=1d0f:8061\n".to_vec()]);
    let data = fill(&mut reader).expect("the chunks read");
    assert_eq!(
        record(&data).map_err(|refused| refused.to_string()),
        Err(
            "the mappings record kind ['ebs'] on ['1d0f:8061', '1d0f:8061'], which is no EBS volume"
                .to_owned()
        )
    );
}

#[test]
fn the_read_stops_one_byte_past_the_bound() {
    let mut reader = Chunks(vec![vec![b'x'; MAPPINGS_BYTES], vec![b'y'; 10]]);
    let data = fill(&mut reader).expect("the chunks read");
    assert_eq!(data.len(), MAPPINGS_BYTES + 1);
    assert_eq!(
        reader.0,
        [vec![b'y'; 9]],
        "nothing past the extra byte is read"
    );
    assert_eq!(
        record(&data).map_err(|refused| refused.to_string()),
        Err(format!(
            "the mappings file is larger than {MAPPINGS_BYTES} bytes"
        ))
    );
}

/// A reader of one byte gives a buffer whose capacity is below [`MAPPINGS_BYTES`]: the limit caps
/// the bytes read and is not the size of the first allocation.
#[test]
fn a_reader_of_one_byte_gives_a_buffer_below_the_limit() {
    let mut reader: &[u8] = b"x";
    let data = fill(&mut reader).expect("the byte reads");
    assert_eq!(data, b"x");
    assert!(
        data.capacity() < MAPPINGS_BYTES,
        "one byte read into a buffer of {} bytes",
        data.capacity()
    );
}

fn refusal(data: &[u8]) -> String {
    record(data).expect_err("the record is refused").to_string()
}

/// A record whose one `nvme.kind` value is a mebibyte of NUL bytes.
fn long_kind() -> Vec<u8> {
    [
        b"nvme.volume=vol-0123456789abcdef0\nnvme.kind=".as_slice(),
        &vec![0; 1 << 20],
        b"\nnvme.pci=1d0f:8061\n",
    ]
    .concat()
}

/// [`EBS`] with 100,000 further `nvme.kind` lines, each of an empty value.
fn many_kinds() -> Vec<u8> {
    [EBS, "nvme.kind=\n".repeat(100_000).as_bytes()].concat()
}

/// A record of valid UTF-8 whose `nvme.volume` and whose one `nvme.pci` value are a mebibyte
/// each, beside the kind `ebs`.
fn long_volume_and_pair() -> Vec<u8> {
    let long = "v".repeat(1 << 20);
    format!("nvme.volume={long}\nnvme.kind=ebs\nnvme.pci={long}\n").into_bytes()
}

/// [`EBS`] with 100,000 further `nvme.pci` lines, each of an empty value.
fn many_pairs() -> Vec<u8> {
    [EBS, "nvme.pci=\n".repeat(100_000).as_bytes()].concat()
}

/// Line counts keep the refusal short even when a damaged mappings file contains long or repeated
/// values. An eligible pair with one more `nvme.kind` line whose value is too long to list is
/// refused with the counts of both keys' lines: the record rule judges every line it counted, also
/// one whose value it does not keep. A record with no volume ends in the sentence of no volume,
/// also where its lines pass the limits.
#[test]
fn a_refusal_of_long_or_many_values_states_the_counts_of_the_lines() {
    assert_eq!(
        refusal("nvme.kind=\n".repeat(9).as_bytes()),
        "the mappings record no volume",
        "nine kind lines and no volume"
    );
    assert_eq!(
        refusal(&long_kind()),
        "the mappings record 1 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume"
    );
    assert_eq!(
        refusal(&many_kinds()),
        "the mappings record 100001 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume"
    );
    let beside = [EBS, format!("nvme.kind={}\n", "x".repeat(257)).as_bytes()].concat();
    assert_eq!(
        refusal(&beside),
        "the mappings record 2 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "an eligible pair and one more kind line that is too long to list"
    );
    let filled = "x".repeat(256 - "1d0f:8061".len());
    let at = format!("nvme.volume=vol-0123456789abcdef0\nnvme.kind={filled}\nnvme.pci=1d0f:8061\n");
    assert_eq!(
        refusal(at.as_bytes()),
        format!("the mappings record kind ['{filled}'] on ['1d0f:8061'], which is no EBS volume"),
        "values of 256 bytes are listed"
    );
    assert_eq!(
        refusal(at.replacen("nvme.kind=", "nvme.kind=x", 1).as_bytes()),
        "the mappings record 1 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "one byte past 256"
    );
    let wide = format!("{}x", "\u{e9}".repeat(123));
    assert_eq!(wide.len() + "1d0f:8061".len(), 256);
    let at = format!("nvme.volume=vol-0123456789abcdef0\nnvme.kind={wide}\nnvme.pci=1d0f:8061\n");
    assert_eq!(
        refusal(at.as_bytes()),
        format!("the mappings record kind ['{wide}'] on ['1d0f:8061'], which is no EBS volume"),
        "two-byte characters that fill 256 bytes are listed"
    );
    assert_eq!(
        refusal(at.replacen("nvme.kind=", "nvme.kind=x", 1).as_bytes()),
        "the mappings record 1 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "one byte past 256 in 134 characters"
    );
    let repeated = |kinds: usize| [EBS, "nvme.kind=\n".repeat(kinds - 1).as_bytes()].concat();
    assert_eq!(
        refusal(&repeated(7)),
        format!(
            "the mappings record kind ['ebs'{}] on ['1d0f:8061'], which is no EBS volume",
            ", ''".repeat(6)
        ),
        "8 values are listed"
    );
    assert_eq!(
        refusal(&repeated(8)),
        "the mappings record 8 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "one value past 8"
    );
}

/// A refusal that states the counts copies no value past the listing's limits: the record rule
/// counts the `nvme.kind` and `nvme.pci` lines as it scans and copies a value only while the
/// refusal could still list it. The values it copied ahead of a limit stay held to the call's
/// end, so what it asks of the allocator for a record of valid UTF-8 is bounded by the
/// listing's limits and not by the file. Each of the four records is valid UTF-8, so its
/// decoded text is the record's own bytes; the decoded text of a record with bytes outside
/// UTF-8 is a copy, which the bound does not cover.
///
/// The bound is 4 KiB, taken from what the sentence can need. The sentence of the counts is 127
/// bytes for the 100,001 lines of one key. Until the scan passes a limit it may hold what a
/// listing would print: at most 8 values of at most 256 bytes together, each behind a handle of
/// three words, 24 bytes on a 64-bit target. Those are 575 bytes, and the bound is seven times
/// that, which leaves room for a text and a list that grow by doubling, where each reallocation
/// counts with its whole new size. The count is of the bytes the call asks for on the test's
/// thread, whether or not it frees them: one handle for each of 100,001 lines is 2.4 MB, one
/// byte for each is 100 KB, and a copy of a long value is a mebibyte, each above the bound.
///
/// The records: 100,000 further kind lines of an empty value, which a scan that bounds the
/// lines of pair values alone copies; one kind value of a mebibyte; a volume of a mebibyte and
/// a pair value of a mebibyte beside one kind, where a rule that copies the volume where it
/// meets it, ahead of the refusal, asks for that mebibyte, and so does one that keeps a pair
/// value past the limits; and 100,000 further pair lines of an empty value, which a scan that
/// bounds the bytes of the pair values it copies, and not their count, copies one by one. Each
/// record is built ahead of the counted call.
#[test]
fn a_refusal_that_states_the_counts_copies_no_value_past_the_listing_s_limits() {
    let records = [
        many_kinds(),
        long_kind(),
        long_volume_and_pair(),
        many_pairs(),
    ];
    for data in &records {
        assert!(
            std::str::from_utf8(data).is_ok() && data.len() <= MAPPINGS_BYTES,
            "each record is valid UTF-8 within the format's byte bound"
        );
    }
    let sentences = [
        "the mappings record 100001 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "the mappings record 1 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "the mappings record 1 nvme.kind and 1 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "the mappings record 1 nvme.kind and 100001 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
    ];
    for (row, (data, sentence)) in records.iter().zip(sentences).enumerate() {
        let (refused, asked) = crate::heap::asked(|| record(data));
        assert_eq!(
            refused.map_err(|refused| refused.to_string()),
            Err(sentence.to_owned()),
            "record {row}"
        );
        assert!(
            asked < 1 << 12,
            "the record rule asked for {asked} bytes behind record {row}: {sentence}"
        );
    }
}

/// The refusal reports line counts when `nvme.kind` and `nvme.pci` together exceed eight lines.
#[test]
fn a_refusal_past_the_cap_by_pair_lines_states_the_counts_of_the_lines() {
    let pairs = [
        b"nvme.volume=vol-0123456789abcdef0\nnvme.kind=ebs\n".as_slice(),
        "nvme.pci=1d0f:8061\n".repeat(8).as_bytes(),
    ]
    .concat();
    assert_eq!(
        refusal(&pairs),
        "the mappings record 1 nvme.kind and 8 nvme.pci lines whose values are too many or too long to list, which is no EBS volume"
    );
    let mixed = [
        b"nvme.volume=vol-0123456789abcdef0\n".as_slice(),
        "nvme.kind=ebs\n".repeat(4).as_bytes(),
        "nvme.pci=1d0f:8061\n".repeat(5).as_bytes(),
    ]
    .concat();
    assert_eq!(
        refusal(&mixed),
        "the mappings record 4 nvme.kind and 5 nvme.pci lines whose values are too many or too long to list, which is no EBS volume",
        "nine values with neither key at eight lines"
    );
}

/// The refusal displays `0xff` as U+FFFD in either `nvme.kind` or `nvme.pci`.
/// Appending `0xff` to `nvme.kind` or `nvme.pci` changes the decoded key, so the refusal reports
/// `[]` for the corresponding field.
#[test]
fn a_byte_outside_utf_8_on_a_kind_or_pair_line_is_refused() {
    let kind = b"nvme.volume=vol-0123456789abcdef0\nnvme.kind=e\xffbs\nnvme.pci=1d0f:8061\n";
    assert_eq!(
        refusal(kind),
        "the mappings record kind ['e\u{fffd}bs'] on ['1d0f:8061'], which is no EBS volume"
    );
    let pair = b"nvme.volume=vol-0123456789abcdef0\nnvme.kind=ebs\nnvme.pci=1d0f:8061\xff\n";
    assert_eq!(
        refusal(pair),
        "the mappings record kind ['ebs'] on ['1d0f:8061\u{fffd}'], which is no EBS volume"
    );
    let kind = b"nvme.volume=vol-0123456789abcdef0\nnvme.kind\xff=ebs\nnvme.pci=1d0f:8061\n";
    assert_eq!(
        refusal(kind),
        "the mappings record kind [] on ['1d0f:8061'], which is no EBS volume",
        "the byte in the kind line's key"
    );
    let pair = b"nvme.volume=vol-0123456789abcdef0\nnvme.kind=ebs\nnvme.pci\xff=1d0f:8061\n";
    assert_eq!(
        refusal(pair),
        "the mappings record kind ['ebs'] on [], which is no EBS volume",
        "the byte in the pair line's key"
    );
}

/// The kind and PCI pair that the binder records for each of its identity rows whose serial is the
/// volume ID.
const RECORDED_BINDINGS: &str = include_str!("../../../kestrike/src/bind/volume_id_bindings.json");

#[test]
fn the_admitted_bindings_are_the_binder_s_recorded_volume_id_pairs() {
    let Ok(Value::Array(rows)) = json::parse(RECORDED_BINDINGS) else {
        panic!("the recorded pairs are a JSON array");
    };
    let mut recorded: Vec<(String, String)> = rows
        .iter()
        .map(|row| match row {
            Value::Array(pair) => match pair.as_slice() {
                [Value::String(kind), Value::String(pci)] => (kind.to_string(), pci.to_string()),
                other => panic!("a recorded pair is a kind and a PCI pair: {other:?}"),
            },
            other => panic!("a recorded pair is an array: {other:?}"),
        })
        .collect();
    let mut admitted: Vec<(String, String)> = VOLUME_ID_BINDINGS
        .iter()
        .map(|(kind, pci)| ((*kind).to_owned(), (*pci).to_owned()))
        .collect();
    recorded.sort();
    admitted.sort();
    assert_eq!(admitted, recorded);
}

const BINDER_MAPPINGS: &str = include_str!("../../../kestrike/src/bind/mappings.rs");

const DATAGRAM: &str = include_str!("../../../kestrike/src/net/datagram.rs");

const NET: &str = include_str!("../../../kestrike/src/net/mod.rs");

/// `MAPPINGS_BYTES` must match the bound the binder builds from its own `NEXT_HOP_BYTES` and
/// `net::datagram::MAX_PEERS`.
#[test]
fn the_reader_s_byte_bound_is_the_binder_s_declared_bound() {
    macro_rules! peers {
        ($width:ident) => {
            (stringify!($width), usize::from($width::MAX))
        };
    }
    let (hop, rest, (width, peers)) = (34_usize, 20_u32, peers!(u16));
    let (binder_code, datagram_code) = (code(BINDER_MAPPINGS), code(DATAGRAM));
    let binder = "crates/kestrike/src/bind/mappings.rs";
    for (source, file, declaration) in [
        (
            &binder_code,
            binder,
            "use crate::net::MAX_PEERS;".to_owned(),
        ),
        (
            &binder_code,
            binder,
            format!("const NEXT_HOP_BYTES: u64 = {hop};"),
        ),
        (
            &binder_code,
            binder,
            format!(
                "pub(crate) const MAPPINGS_BYTES: u64 = MAX_PEERS as u64 * NEXT_HOP_BYTES + (1 << {rest});"
            ),
        ),
        (
            &datagram_code,
            "crates/kestrike/src/net/datagram.rs",
            format!("pub const MAX_PEERS: usize = {width}::MAX as usize;"),
        ),
    ] {
        assert_eq!(
            source
                .lines()
                .filter(|line| line.trim_end() == declaration)
                .count(),
            1,
            "{file} holds the line `{declaration}` once outside comments and literals"
        );
    }
    let net = code(NET);
    let exports = net
        .split("pub use datagram::{")
        .skip(1)
        .filter_map(|after| after.split_once('}'))
        .filter(|(group, _)| group.split(',').any(|item| item.trim() == "MAX_PEERS"))
        .count();
    assert_eq!(
        exports, 1,
        "crates/kestrike/src/net/mod.rs re-exports `MAX_PEERS` of `datagram` once under its own name"
    );
    assert_eq!(MAPPINGS_BYTES, peers * hop + (1 << rest));
}

/// The read of the mappings file, which keeps an open of its own for the open's error, holds
/// the rule of an open that does not wait.
#[test]
fn the_mappings_file_s_read_waits_for_no_end_and_reads_a_regular_file_alone() {
    crate::hardware_host::within::waits_for_no_end("the mappings file's read", |path| {
        read_closing(path, fs::File::metadata, close).is_ok()
    });
}

/// The read of the mappings file opens with `O_NOCTTY`. A session leader with no controlling
/// terminal that opens a terminal without the flag takes it as its controlling terminal, and the
/// open of `/dev/tty` then succeeds where it failed with `ENXIO`. The case starts the test
/// executable again as such a leader, reads a terminal's path through `read_closing`, which
/// refuses it as no regular file, and holds `/dev/tty` to `ENXIO` behind the read; a plain open
/// of the same path then gives the session the terminal, so the path is one that could.
#[test]
fn a_terminal_at_the_mappings_path_does_not_become_the_controlling_terminal() {
    use crate::restart::{rerun, started_again};
    use rustix::process::{getpgid, getppid, setpgid, setsid};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    const START: &str = "KESTRIKE_MAPPINGS_TERMINAL_START";
    if started_again(START).is_none() {
        let launcher =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        rerun(
            launcher,
            module_path!(),
            "a_terminal_at_the_mappings_path_does_not_become_the_controlling_terminal",
            START,
        );
        return;
    }
    // `setsid` fails with `EPERM` for a process-group leader, so the case joins its parent's group.
    let parent = getppid().expect("the rerun case has a parent");
    let group = getpgid(Some(parent)).expect("the parent's group reads");
    setpgid(None, Some(group)).expect("the case joins its parent's group");
    setsid().expect("the case leads a new session");
    let controlling = || {
        fs::File::open("/dev/tty")
            .map(drop)
            .map_err(|error| error.raw_os_error())
    };
    let none = Err(Some(libc::ENXIO));
    assert_eq!(controlling(), none, "the new session has a terminal");
    let (mut controller, mut terminal) = (-1, -1);
    // SAFETY: `controller` and `terminal` each give writable storage for one descriptor, and
    // `openpty` takes null pointers for its three optional arguments.
    let opened = unsafe {
        libc::openpty(
            &raw mut controller,
            &raw mut terminal,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(opened, 0, "{}", io::Error::last_os_error());
    // The controller stays open until the process exits, so the terminal meets no hangup once
    // the session takes it.
    // SAFETY: `openpty` returned 0, so `terminal` is an open descriptor that this call alone owns.
    let terminal = unsafe { OwnedFd::from_raw_fd(terminal) };
    let path = fs::read_link(format!("/proc/self/fd/{}", terminal.as_raw_fd()))
        .expect("the terminal's path reads");
    let refused = read_closing(&path, fs::File::metadata, close).expect_err("no regular file");
    assert!(
        refused.to_string().contains("not a regular file"),
        "{refused}"
    );
    assert_eq!(controlling(), none, "the read took the terminal");
    let _taken = fs::File::open(&path).expect("the terminal opens");
    assert_eq!(
        controlling(),
        Ok(()),
        "an open without O_NOCTTY gives this session the terminal"
    );
}
