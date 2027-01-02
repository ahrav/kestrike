//! The client case of the end-to-end benchmark's comparison, the one case of the hardware
//! profile `end-to-end`.
//!
//! The case starts three children in turn, each under its share of the case's deadline: the
//! benchmark's program, `kestrike-end-to-end measure`, whose owner the lab started ahead of
//! the role; the pair program, `measure-pair lines`, on the program's samples file with the
//! digest the program printed; and the comparison, `measure-compare rows`, on the pair
//! program's lines. It relays each line of a child's standard output to its own standard
//! error: the harness writes the case's name and its `ok` on standard output, and the lane
//! reads a witness in either stream. It fails, and starts no later child, where a child ends
//! at another status than 0, prints no line it owes, outlives its share, leaves a transcript
//! that is not whole or prints a line that the relay refuses: the client case writes each
//! line with `writeln!` on its locked standard error, and a write that the stream does not
//! take ends the wait for the child as a cause of its own, while the case still holds the
//! child.
//!
//! A share bounds the case's wait for a child and names no instant. At each
//! look the case takes a line or the reading thread's last message that is queued then, also
//! one that was queued behind the share's end. With nothing queued and the pipe open it takes
//! the share's end. Behind the pipe's end it takes the child's status ahead of the share's
//! end, and it waits for that status only while time is left. So a child that prints past its
//! share and then ends at status 0 passes where each look found a line queued, read up to the
//! bound of WHOLE TRANSCRIPT, and one whose next line or last message is not queued at a look
//! behind its share's end fails by the share. A program that fails so and is left standing is
//! handed back without its pipe. The reading thread lets that pipe go at a send of its own
//! that fails, which is at the program's next whole line or at one byte past the bound where
//! no line end comes; at the pipe's end; and at the latest at the end of the test process. A
//! later write of the program then meets a closed pipe. That write fails with the system's
//! word and ends no process, at any place of the program's run, since the Rust runtime sets
//! SIGPIPE ignored ahead of the program's `main`. The program writes its lines behind its
//! client's stop. A row of
//! the targets file that the pair program printed no line for fails the case behind the
//! comparison, which names the row. A comparison that ended at status 0 passes the case only
//! behind the closing line of CLOSING LINE HELD.
//!
//! The inputs are the variables `KESTRIKE_END_TO_END_` with the names of [`INPUTS`]: the
//! built program; its settings file, which holds the credential and which the case never
//! opens; the path that the settings file gives for the samples file; `OWNER`, the two
//! digests of the owner's patch set as the run's order states them, with one space between,
//! or `none`; the tools binary; the kind's sealed workload and targets files; the client
//! class's sustained rate; the record; and a directory for the case's files, which the case
//! also names as the top level that the tools binary takes and that neither tool reads. The
//! case reads the record, the workload file and the targets file ahead of its first child and
//! names them to the tools by path, with no copy made: WORKLOAD HELD and ROWS HELD hold for
//! the bytes of that read, and INPUTS HELD reads the three again behind the last child's end,
//! on a run that failed nowhere before.
//!
//! Invariants owned by this module:
//!
//! - WORKLOAD HELD: ahead of its first child the case reads the SHA-256 of the workload file
//!   and the record's `workload_sha256`, and fails with both where they differ. No input of
//!   the comparison states the run's workload, so a run of another workload would otherwise
//!   be compared without a word.
//! - ROWS HELD: ahead of its first child the case reads the targets of the record's `rows`
//!   and the ids of the targets file's rows, and fails with both lists where they are not
//!   the same set. The comparison judges the rows of the record alone and notes a line of
//!   another target on its error stream, which the case keeps in a file, so a sealed target
//!   that the record has no row for would otherwise be judged by nothing. A row of either
//!   file that holds no text under that member fails the case there as well, by the file and
//!   the row's index: left out of its list, such a row would leave the two lists the same
//!   set over files whose rows are not.
//! - INPUTS HELD: the record, the workload file and the targets file are each a regular file
//!   of at most [`FILE_BYTES`] bytes, read through one function ahead of the first child: a
//!   file of another kind and a longer one fail the case by the path, and a link is followed.
//!   The case keeps the SHA-256 of each read. On a run that failed nowhere before, behind the
//!   last child's end and the look for the comparison's closing line, it reads the three
//!   again in turn through that function and fails at the first that it no longer reads or
//!   whose SHA-256 is another, by its path: the tools open the files by path behind the first
//!   read, and no copy is made. The comparison can print its closing line ahead of its exit;
//!   the second read stands behind the exit. A file that is replaced and put back between the
//!   two reads is not seen, nor one that changes behind its second read. Where a child, a
//!   missing row or a missing closing line failed the case, that failure stands and no second
//!   read is made.
//! - CLOSING LINE HELD: behind a comparison that ended at status 0 the case passes only where
//!   the comparison's output holds exactly one line that opens with `COMPARED` and a space,
//!   that line is the output's last, the text behind the word reads as JSON, and its `rows`
//!   and its `clear` are each the count of the record's rows. It fails otherwise, by the
//!   count of such lines, by the reader's error or by the two values that the line states.
//!   The case reads no `COMPARE` line and repeats no arithmetic of the comparison. The tool
//!   takes its closing line and its status from one count, so the line fails the case under
//!   a tools binary whose status and report disagree, a faulty one or a foreign one.
//! - WHOLE TRANSCRIPT: a child's standard output is its transcript only where the read
//!   reached the pipe's end over lines of UTF-8 text and at most [`TRANSCRIPT_BYTES`] bytes.
//!   A line that is no UTF-8 text, a read that fails and a transcript of more bytes each
//!   fail the case by the child's name, its process number and the cause, behind the relayed
//!   lines ahead of the cut, and no later child starts. The read stops one byte past the
//!   bound, also inside a line, so the case keeps no more than the bound and one byte of a
//!   child that prints without end; its buffered reader can take up to one buffer more than
//!   that from the pipe, which it drops with the reader. The line that crosses the bound is
//!   handed to nobody. A transcript of exactly the bound passes. No case fails a read of the
//!   pipe.
//! - NO ERROR STREAM RELAYED: a child's standard error goes to a new file of mode 0600 in
//!   the case's directory and to neither stream of the case: the lane counts the case's
//!   streams, and the sentence of a start that the program was refused can hold a path of
//!   the settings file. A child that ended at another status than 0 fails the case by the
//!   child's name, its status and that file; a child past its share, one whose transcript is
//!   not whole and one whose line the relay refused, by the child's name, its process number,
//!   the cause and that file, and a program among them that one look found ended by its
//!   status as well; a child that did not start by the child's name and the error; and a
//!   child that printed no line it owes by the child's name and what it printed: the
//!   program's counts of `statuses` lines and of digest lines, the rows that the pair program
//!   printed no line for with the comparison's end, and for the comparison that it printed no
//!   closing line, the count of its closing lines where they are not one line that ends its
//!   output, or what its closing line states.
//! - NO SIGNAL TO THE PROGRAM: the program holds a device, parks for good behind a contained
//!   start or stop, and a signal that ends it runs no stop of its port. Where it outlives its
//!   share, its transcript is not whole or the relay refuses a line of it, the case sends it
//!   no signal and makes one look at its status, which does not wait. A program that the look
//!   finds ended fails the case with its process number, the cause and that status: the look
//!   reaped it, the failure says nothing of a program that stands, and none is handed back.
//!   Where the look gives no status or fails, the case fails with the program's process
//!   number and leaves it standing. Behind a transcript that is not whole the failure of a
//!   program left standing holds the program's pipe as well, open while the failure lives,
//!   and nothing reads it: a program that writes on can block on the full pipe. The case
//!   keeps the pipe open no longer than itself: the client case drops the failure in its
//!   panic, and the end of the test process closes the pipe in any build, so a still later
//!   write of the program can
//!   meet a closed pipe: that write fails with the system's word and ends no process, at any
//!   place of the program's run, since the Rust runtime sets SIGPIPE ignored ahead of the
//!   program's `main`. Behind a share's end and behind a refused relay the
//!   failure holds no pipe. The reading thread lets that pipe go at a send of its own that
//!   fails, which is at the program's next whole line or at one byte past the bound where no
//!   line end comes; at the pipe's end; and at the latest at the end of the test process. A
//!   later write of the program meets a closed pipe there as well. The case sends the program
//!   no signal, and the closed pipe ends no program at any place of its run, behind a
//!   share's end as behind a cut: the Rust runtime sets SIGPIPE ignored ahead of the
//!   program's `main`, so the write fails with the system's word. The program writes its
//!   lines behind its client's stop. The two
//!   tools hold no device, and a tool past its share, with such a transcript or with a line
//!   that the relay refused is killed and reaped.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::bind::Host;
use crate::bind::fixture::{executable_beside, spawn_quiet, temp_base};
use crate::net::ena_hardware_tests::hex;

/// The case's inputs, each the name behind `KESTRIKE_END_TO_END_`, in the manifest's order.
const INPUTS: &str =
    "PROGRAM SETTINGS SAMPLES OWNER TOOLS WORKLOAD TARGETS SUSTAINED_BITS BASELINE DIRECTORY";

/// The shares of the case's deadline in seconds: the program's, the pair program's and the
/// comparison's. No run has measured them.
const SHARES: [u64; 3] = [1500, 180, 30];

/// INPUTS HELD: the most bytes of the record, of the workload file and of the targets file.
/// It is the bound that the two tools hold on the files the case shares with them:
/// `measure-pair` on the workload file and the targets file, `measure-compare` on the record
/// and the targets file. So for its size the case refuses no file of the three that a tool
/// takes, and takes none that a tool refuses, where the file's size stands still. The case
/// and the two tools hold the one figure and judge a size in different ways, the case by the
/// bytes it reads and a tool by the length that the opened file reports and a read held to
/// that length, so a file that grows behind a tool's read of its length can pass the case and
/// be refused by that tool. It is not the bound of every file a tool takes: `measure-pair`
/// takes its samples file under a larger one.
const FILE_BYTES: u64 = 1 << 20;

/// WHOLE TRANSCRIPT: the most bytes of one child's standard output. It is the most that the
/// comparison takes of its lines file, which the case writes from the pair program's
/// transcript. [`child`] passes a transcript of exactly the bound. Its reader takes off each
/// line's line feed, and a carriage return ahead of it, and [`held`] writes each line with
/// one line feed. So a transcript of exactly the bound whose last line has no line feed gives
/// a lines file of one byte more where no line ended in a carriage return and a line feed,
/// and each line that ended in both makes the file one byte shorter. The comparison judges
/// the size of the lines file as the case wrote it.
const TRANSCRIPT_BYTES: u64 = 1 << 20;

/// What a failed run leaves: its sentence and, where the program outlived its share, its
/// transcript was not whole or the relay refused a line of it, and one look found no status
/// of it, the program as the case left it. Behind such a transcript the program's `stdout`
/// holds the pipe of its standard output, which stays open while this value lives and which
/// nothing reads. Behind a share's end and behind a refused relay it holds none: the reading
/// thread lets the pipe go at a send of its own that fails, which is at the program's next
/// whole line or at one byte past the bound where no line end comes; at the pipe's end; and
/// at the latest at the end of the test process. A write of the program behind that meets a
/// closed pipe: it fails with the system's word and ends no process, at any place of the
/// program's run, since the Rust runtime sets SIGPIPE ignored ahead of the program's `main`.
struct Failed {
    said: String,
    standing: Option<Child>,
}

impl From<String> for Failed {
    fn from(said: String) -> Self {
        let standing = None;
        Failed { said, standing }
    }
}

/// The path of a new entry of `directory`, named for `stem`, this process and the wall clock.
fn named(directory: &Path, stem: &str) -> PathBuf {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = since.map_or(0, |since| since.as_nanos());
    directory.join(format!("{stem}.{}.{nanos}", std::process::id()))
}

/// Creates the file `path` new, with mode 0600.
fn created(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    let created = options.write(true).create_new(true).mode(0o600).open(path);
    created.map_err(|error| format!("{}: {error}", path.display()))
}

/// Starts `command` as the child `name` under the spawn guard, with its standard output on a
/// pipe and its standard error in a new file of `directory`, hands each line of its standard
/// output to `relay` as the line arrives, and returns the lines once the child ended at
/// status 0 with no wait run out: `share` bounds each wait and counts from the child's start.
/// A thread reads the pipe, since a parked program never closes it, and hands over each line,
/// or one last message with the cause and the pipe where WHOLE TRANSCRIPT fails: a line that
/// is no UTF-8 text, a read that fails, or more than [`TRANSCRIPT_BYTES`] bytes. The share
/// bounds the wait for a line, for that message and for the child's exit, and names no
/// instant. At each look the loop takes a line or the thread's last message that is queued
/// then, also one that was queued behind the share's end. With nothing queued and the pipe
/// open it takes the share's end. Behind the pipe's end it takes the child's status ahead of
/// the share's end, and waits for that status only while time is left. So a child that prints
/// past its share and then ends at status 0 passes where each look found a line queued, up to
/// that bound, and one whose next line or last message is not queued at a look behind the
/// share's end fails by the share. A line that `relay` refuses ends the loop at that line, as
/// a cause of its own with the refusal's error, while the child is still held.
///
/// # Errors
///
/// A child that does not start, which is neither handed back nor killed. A child that ends
/// at another status than 0, which the look that found its status reaped. A child that fails
/// by its `share`, whose transcript is not whole or whose line `relay` refuses. One that is
/// `kept` gets one look at its status, which sends no signal and does not wait: where the
/// look gives a status, it reaped the child, the sentence states the cause and that status,
/// and no child is handed back; where it gives none or fails, the child is handed back as it
/// stands, with the pipe in its `stdout` where the thread gave the pipe back and without it
/// behind the share's end and behind a refused relay. Every other is killed and reaped, so
/// that the reap of one that ended by itself states its own end. A kill that fails skips the
/// wait, and the sentence still reads `was killed`, with the kill's error where the reap's
/// result stands; the wait on a killed tool has no deadline.
fn child(
    (name, kept): (&str, bool),
    command: &mut Command,
    directory: &Path,
    share: Duration,
    relay: &mut dyn FnMut(&str) -> io::Result<()>,
) -> Result<Vec<String>, Failed> {
    let errors = named(directory, name);
    let (stream, file) = (created(&errors)?, errors.display());
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let quiet = spawn_quiet();
    let spawned = command.stderr(stream).spawn();
    drop(quiet);
    let mut child = spawned.map_err(|error| format!("{name} did not start: {error}"))?;
    let end = Instant::now() + share;
    let out = child
        .stdout
        .take()
        .expect("the child's standard output is a pipe");
    let (lines, arrived) = channel();
    std::thread::spawn(move || {
        let mut out = BufReader::new(out).take(TRANSCRIPT_BYTES + 1);
        let cut = loop {
            let line = out.by_ref().lines().next();
            match line {
                // The bound is looked at ahead of the line: the read stops there, inside a
                // character or a line, and what it took last is no line of the child's.
                _ if out.limit() == 0 => {
                    break format!("printed more than {TRANSCRIPT_BYTES} bytes");
                }
                Some(Ok(line)) => {
                    if lines.send(Ok(line)).is_err() {
                        return;
                    }
                }
                Some(Err(error)) => {
                    break format!("broke the read of its standard output ({error})");
                }
                None => return,
            }
        };
        let _ = lines.send(Err((cut, out.into_inner().into_inner())));
    });
    let late = format!("did not end inside its share of {share:?}");
    let mut printed = Vec::new();
    let ended = loop {
        let left = end.saturating_duration_since(Instant::now());
        match arrived.recv_timeout(left) {
            Ok(Ok(line)) => {
                if let Err(error) = relay(&line) {
                    break Err(format!(
                        "printed a line that the case's relay refused ({error})"
                    ));
                }
                printed.push(line);
            }
            // The pipe goes back to the child: a program that is left standing keeps it open.
            Ok(Err((cut, pipe))) => {
                child.stdout = Some(pipe);
                break Err(cut);
            }
            Err(RecvTimeoutError::Timeout) => break Err(late),
            // The pipe has ended: the child's exit is looked for until the share's end.
            Err(RecvTimeoutError::Disconnected) => match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if !left.is_zero() => std::thread::sleep(Duration::from_millis(5)),
                Ok(None) | Err(_) => break Err(late),
            },
        }
    };
    let numbered = format!("{name}, process {}", child.id());
    let mut standing = None;
    let said = match &ended {
        Ok(status) if status.success() => return Ok(printed),
        Ok(status) => format!("{name} ended at {status}"),
        // NO SIGNAL TO THE PROGRAM: the one look sends no signal and does not wait. A status
        // is the child's reap, so nothing stands and nothing is handed back.
        Err(cause) if kept => match child.try_wait() {
            Ok(Some(status)) => format!("{numbered}, {cause} and has ended at {status}"),
            Ok(None) | Err(_) => {
                standing = Some(child);
                format!("{numbered}, {cause} and is left standing")
            }
        },
        Err(cause) => {
            let reaped = child.kill().and_then(|()| child.wait());
            format!("{numbered}, {cause} and was killed, {reaped:?}")
        }
    };
    let said = format!("{said}; its error stream is {file}");
    Err(Failed { said, standing })
}

/// The bytes of the file `path` and their SHA-256 in hexadecimal digits. INPUTS HELD: the
/// file is a regular file of at most [`FILE_BYTES`] bytes. The open does not wait on a FIFO,
/// and the file's kind is read from the descriptor that the bytes are then read through.
fn read(path: &str) -> Result<(Vec<u8>, String), String> {
    let opened = Host::regular(Path::new(path));
    let read = opened.and_then(|file| Host::bytes_within(file, FILE_BYTES));
    let read =
        read.map_err(|error| format!("{path}: {error}, where the case reads a regular file"))?;
    let bytes = read.ok_or_else(|| format!("{path}: holds more than {FILE_BYTES} bytes"))?;
    let digest = hex(&Sha256::digest(&bytes));
    Ok((bytes, digest))
}

/// ROWS HELD: the text under `key` of each row of the list `list` of `file`, the JSON value
/// of the file at `path`, in the file's order.
///
/// # Errors
///
/// The path, the list and the index of the first row that holds no text under `key`.
fn names<'f>(
    path: &str,
    file: &'f serde_json::Value,
    list: &str,
    key: &str,
) -> Result<Vec<&'f str>, String> {
    let rows = file[list].as_array().into_iter().flatten().enumerate();
    let name = |(at, row): (usize, &'f serde_json::Value)| {
        let unnamed = || format!("{path}: {list}[{at}] holds no text {key}");
        row[key].as_str().ok_or_else(unnamed)
    };
    rows.map(name).collect()
}

/// One run of the case over `inputs`, the values of [`INPUTS`] in their order, with `shares`
/// as the three children's shares; `relay` takes each line of a child's standard output, and
/// a line that it refuses fails the run. The
/// calls stand in the run's order: the first read of the three files, the program, the pair
/// program, the comparison, the look for the comparison's closing line and, on a run that
/// failed nowhere before, the second read of INPUTS HELD, which reads the three in turn and
/// fails at the first.
///
/// # Errors
///
/// The sentence of each failure that the module's text states, with the program where the
/// case left it standing.
fn held(
    inputs: &[String; 10],
    shares: [Duration; 3],
    relay: &mut dyn FnMut(&str) -> io::Result<()>,
) -> Result<(), Failed> {
    let [
        program,
        settings,
        samples,
        owner,
        tools,
        workload,
        targets,
        rate,
        record,
        dir,
    ] = inputs.each_ref().map(String::as_str);
    let dir = Path::new(dir);
    let json = |path: &str, bytes: &[u8]| -> Result<serde_json::Value, String> {
        serde_json::from_slice(bytes).map_err(|error| format!("{path}: {error}"))
    };
    // WORKLOAD HELD: both reads stand ahead of the first child.
    let ((_, played), (bytes, noted)) = (read(workload)?, read(record)?);
    let recorded = json(record, &bytes)?;
    let stated = recorded["workload_sha256"].as_str().unwrap_or("no text");
    if played != stated {
        let played = format!("the workload file's SHA-256 is {played}");
        return Err(format!("{played}, and the record states {stated}").into());
    }
    let (bytes, drawn) = read(targets)?;
    let sealed = json(targets, &bytes)?;
    // INPUTS HELD: the SHA-256 of each file's first read, for the read behind the comparison.
    let first = [(workload, played), (record, noted), (targets, drawn)];
    let ids = names(targets, &sealed, "targets", "id")?;
    if ids.is_empty() {
        return Err(format!("{targets}: the targets file holds no row").into());
    }
    // ROWS HELD: the two lists are compared as sets, ahead of the first child.
    let listed = names(record, &recorded, "rows", "target")?;
    let lacks = |list: &[&str], other: &[&str]| other.iter().any(|name| !list.contains(name));
    if lacks(&listed, &ids) || lacks(&ids, &listed) {
        let listed = format!("the record's rows name {listed:?}");
        return Err(format!("{listed}, and the targets file's rows name {ids:?}").into());
    }

    let (mut measure, name) = (Command::new(program), "kestrike-end-to-end");
    let owner = owner.split(' ').filter(|_| owner != "none");
    measure.args(["measure", settings]).args(owner);
    let printed = child((name, true), &mut measure, dir, shares[0], relay)?;
    let statuses = printed.iter().filter(|line| line.starts_with("statuses "));
    let digests = printed
        .iter()
        .filter_map(|line| line.strip_prefix("samples_sha256 "));
    let (statuses, digests) = (statuses.count(), digests.collect::<Vec<&str>>());
    let (3, &[digest]) = (statuses, &digests[..]) else {
        let lines = format!(
            "{statuses} statuses lines and {} digest lines",
            digests.len()
        );
        return Err(format!("{name} printed {lines}, where it owes three and one").into());
    };

    let (kept, lines) = (
        named(dir, "measure-pair-record"),
        named(dir, "measure-lines"),
    );
    let mut pair = Command::new(tools);
    let words = [
        "measure-pair",
        "lines",
        "--workload",
        workload,
        "--samples",
        samples,
    ];
    pair.arg(dir).args(words).args(["--samples-sha256", digest]);
    pair.args([
        "--sustained-bits-per-second",
        rate,
        "--targets",
        targets,
        "--record",
    ]);
    let printed = child(
        ("measure-pair", false),
        pair.arg(kept),
        dir,
        shares[1],
        relay,
    )?;
    let text: String = printed.iter().map(|line| format!("{line}\n")).collect();
    let written = created(&lines)?.write_all(text.as_bytes());
    written.map_err(|error| format!("{}: {error}", lines.display()))?;
    let opens = |id: &&str| format!("MEASURE {{\"target\": \"{id}\", ");
    let shown = |id: &&str| printed.iter().any(|line| line.starts_with(&opens(id)));
    let left_out: Vec<&str> = ids.into_iter().filter(|id| !shown(id)).collect();

    let mut compare = Command::new(tools);
    compare
        .arg(dir)
        .args(["measure-compare", "rows", "--lines"]);
    compare
        .arg(&lines)
        .args(["--baseline", record, "--targets", targets]);
    let compared = child(
        ("measure-compare", false),
        &mut compare,
        dir,
        shares[2],
        relay,
    );
    if !left_out.is_empty() {
        let ended = compared.map_or_else(|failed| failed.said, |_| "the comparison passed".into());
        return Err(format!("measure-pair printed no line for {left_out:?}; {ended}").into());
    }
    // CLOSING LINE HELD: one closing line, the last line of the comparison's output, whose
    // `rows` and `clear` are each the count of the record's rows.
    let report = compared?;
    let closes = |line: &&String| line.starts_with("COMPARED ");
    let (lines, last) = (report.iter().filter(closes).count(), report.last());
    let closing = match (lines, last.and_then(|line| line.strip_prefix("COMPARED "))) {
        (0, _) => return Err("measure-compare printed no closing line".to_owned().into()),
        (1, Some(closing)) => closing,
        _ => {
            let owed = "where it owes one, as its last line";
            return Err(format!("measure-compare printed {lines} closing lines, {owed}").into());
        }
    };
    let closing: serde_json::Value = serde_json::from_str(closing)
        .map_err(|error| format!("measure-compare's closing line is no JSON text: {error}"))?;
    let owed = serde_json::json!(recorded["rows"].as_array().map_or(0, Vec::len));
    let (rows, clear) = (&closing["rows"], &closing["clear"]);
    if *rows != owed || *clear != owed {
        let stated = format!("measure-compare's closing line states rows {rows} and clear {clear}");
        let owed = format!("states {owed} for each, the count of the record's rows");
        return Err(format!("{stated}, where a run that passes {owed}").into());
    }
    // INPUTS HELD: the comparison, the last child, has ended, and its closing line was found.
    // Each file is read again in turn and held to the SHA-256 of its first read.
    for (path, digest) in first {
        if read(path)?.1 != digest {
            let other = format!("{path}: its SHA-256 is not the one that the case read");
            return Err(format!("{other} ahead of its first child").into());
        }
    }
    Ok(())
}

/// The client case's relay: writes `line` and one line feed through `out` and returns what the
/// write returned, so a line that the stream does not take whole reaches [`held`] as the
/// relay's refusal.
fn relay_to(out: &mut dyn Write, line: &str) -> io::Result<()> {
    writeln!(out, "{line}")
}

/// The client role of the profile `end-to-end`: one measured run of the benchmark, held
/// against the recorded baseline. The lane's witnesses are the harness's `ok` line for this
/// case and the comparison's closing line among the lines the case relays. The relay is
/// [`relay_to`] over the locked standard error: it writes each line there and hands a refused
/// write back to [`held`], which fails the case by it: `eprintln!` would panic there, past
/// the kill and the reap of the child that printed the line.
#[test]
#[ignore = "needs the host pair with a supervised owner serving, the built program kestrike-end-to-end with its settings file, the tools binary, the recorded baseline and the KESTRIKE_END_TO_END_* inputs"]
fn the_client_holds_a_measured_run_against_the_baseline() {
    let inputs = INPUTS.split(' ').map(|name| {
        let name = format!("KESTRIKE_END_TO_END_{name}");
        std::env::var(&name).unwrap_or_else(|_| panic!("{name} is not set"))
    });
    let inputs: Vec<String> = inputs.collect();
    let inputs = inputs.try_into().expect("the case reads ten inputs");
    let shares = SHARES.map(Duration::from_secs);
    let mut relay = |line: &str| relay_to(&mut io::stderr().lock(), line);
    if let Err(failed) = held(&inputs, shares, &mut relay) {
        panic!("{}", failed.said);
    }
}

/// The lines of a program that closed its samples file: one line for each measured phase and
/// the line of the file's digest.
const PROGRAM: &str = "statuses load {}\nstatuses steady {}\nstatuses saturation {\"503\":2}\n\
                       samples_sha256 \
                       00000000000000000000000000000000000000000000000000000000000000ee\n";

/// The stand-in workload file, whose SHA-256 the recorded baseline states.
const WORKLOAD: &str = "{\"kind\": \"io2-served\"}\n";

/// A recorded artifact of the comparison's own cases, by its name.
macro_rules! recorded {
    ($name:literal) => {
        include_str!(concat!(
            "../../../../kestrike-tools/tests/measure_compare/",
            $name
        ))
    };
}

const PASSING: &str = recorded!("passing.lines");

/// The body of a stand-in that notes the count of its words and the words, prints `text` and
/// goes on with the lines `then`. The note in the file `started` shows that a stand-in reached
/// the first line of its body, and not that it started: a child that started and did not
/// reach that line leaves none.
fn printing_then(text: &str, then: &str) -> String {
    format!("echo \"$# $*\" >> \"${{0%/*}}/started\"\ncat <<'END'\n{text}END\n{then}")
}

/// The body of a stand-in that notes the count of its words and the words, prints `text` and
/// ends at `status`.
fn printing(text: &str, status: u8) -> String {
    printing_then(text, &format!("exit {status}\n"))
}

/// The lines of a stand-in that print one line that is no UTF-8 text: the byte 0xff.
const NO_TEXT: &str = "printf '\\377\\n'\n";

/// The body of a stand-in that notes the count of its words and the words and stays a minute.
/// Each stand-in that stays sleeps sixty seconds: a host that stops the test process for that
/// long can change a case's result, and an assertion that fails ahead of a case's cleanup can
/// leave such a stand-in running until its sleep ends.
const STAYING: &str = "echo \"$# $*\" >> \"${0%/*}/started\"\nexec sleep 60\n";

/// Shares in milliseconds that no stand-in reaches.
const WIDE: [u64; 3] = [120_000; 3];

/// A new scratch directory for one run of the case, and the run's inputs: a stand-in program
/// of the body `program`, a stand-in tools binary whose pair program and comparison are the
/// bodies `pair` and `compare` and whose comparison keeps a copy of its lines file as
/// `compared`, `baseline` as the record where one is given, `workload` as the workload file,
/// `targets` as the targets file and `owner` as the owner's digests.
fn laid(
    [program, pair, compare]: [&str; 3],
    (baseline, workload, targets): (Option<&str>, &str, &str),
    owner: &str,
) -> (PathBuf, [String; 10]) {
    let dir = crate::scratch::own_dir(&temp_base(), "end-to-end", 0o700);
    let tools = format!(
        "#!/bin/sh\ncase \"$2\" in\nmeasure-pair)\n{pair};;\nmeasure-compare)\n\
         cp \"$5\" \"${{0%/*}}/compared\"\n{compare};;\nesac\n"
    );
    executable_beside(
        &dir.join("program"),
        &format!("#!/bin/sh\n{program}"),
        || {},
    );
    executable_beside(&dir.join("tools"), &tools, || {});
    fs::write(dir.join("workload.json"), workload).unwrap();
    fs::write(dir.join("targets.json"), targets).unwrap();
    fs::write(dir.join("baseline.json"), baseline.unwrap_or_default()).unwrap();
    if baseline.is_none() {
        fs::remove_file(dir.join("baseline.json")).unwrap();
    }
    fs::create_dir(dir.join("files")).unwrap();
    let names = "program settings samples - tools workload.json targets.json - baseline.json files";
    let at = |name: &str| dir.join(name).display().to_string();
    let mut inputs: Vec<String> = names.split(' ').map(at).collect();
    (inputs[3], inputs[7]) = (owner.to_owned(), "3750000000".to_owned());
    let inputs: [String; 10] = inputs.try_into().expect("ten inputs");
    (dir, inputs)
}

/// One run of the case over `inputs`, which [`laid`] gave with the directory `dir`, with
/// `shares` in milliseconds. It gives the run's end, the lines the run relayed and the lines
/// of the stand-ins' starts.
fn run(
    dir: &Path,
    inputs: &[String; 10],
    shares: [u64; 3],
) -> (Result<(), Failed>, Vec<String>, String) {
    let mut relayed = Vec::new();
    let mut relay = |line: &str| {
        relayed.push(line.to_owned());
        Ok(())
    };
    let ended = held(inputs, shares.map(Duration::from_millis), &mut relay);
    let started = fs::read_to_string(dir.join("started")).unwrap_or_default();
    (ended, relayed, started)
}

/// One run of the case over a new scratch directory that [`laid`] fills, with `shares` in
/// milliseconds. It gives the directory, the run's end, the lines the run relayed and the
/// lines of the stand-ins' starts.
fn ran(
    bodies: [&str; 3],
    files: (Option<&str>, &str, &str),
    (owner, shares): (&str, [u64; 3]),
) -> (PathBuf, Result<(), Failed>, Vec<String>, String) {
    let (dir, inputs) = laid(bodies, files, owner);
    let (ended, relayed, started) = run(&dir, &inputs, shares);
    (dir, ended, relayed, started)
}

/// The sentence of a run that failed. A run that passed fails the caller at its own line.
#[track_caller]
fn said(ended: Result<(), Failed>) -> String {
    ended.expect_err("the run fails").said
}

/// The recorded baseline with the workload file whose SHA-256 it states and the recorded
/// targets file, whose rows are the baseline's.
const HELD: (Option<&str>, &str, &str) = (
    Some(recorded!("baseline.json")),
    WORKLOAD,
    recorded!("targets.json"),
);

/// A passing run starts the program with the owner's two digests as two words, the pair
/// program on the samples file with the digest the program printed, and the comparison on a
/// file of the pair program's lines, each with the count of words its line opens with, and
/// relays each line of the three in its order.
#[test]
fn a_passing_run_starts_its_three_children_in_turn_and_relays_each_line() {
    let report = recorded!("passing.out");
    let (program, pair, compare) = (
        printing(PROGRAM, 0),
        printing(PASSING, 0),
        printing(report, 0),
    );
    let owner = format!("{} {}", "a".repeat(64), "b".repeat(64));
    let (dir, ended, relayed, started) = ran([&program, &pair, &compare], HELD, (&owner, WIDE));
    assert!(ended.is_ok(), "{}", said(ended));
    assert_eq!(
        relayed,
        [PROGRAM, PASSING, report]
            .concat()
            .lines()
            .collect::<Vec<_>>()
    );
    let (top, started) = (dir.display(), started.lines().collect::<Vec<_>>());
    let digest = &PROGRAM.lines().last().unwrap()["samples_sha256 ".len()..];
    let pair = format!(
        "15 {top}/files measure-pair lines --workload {top}/workload.json --samples {top}/samples \
         --samples-sha256 {digest} --sustained-bits-per-second 3750000000 --targets \
         {top}/targets.json --record {top}/files/measure-pair-record."
    );
    let compare = format!("9 {top}/files measure-compare rows --lines {top}/files/measure-lines.");
    let inputs = format!(" --baseline {top}/baseline.json --targets {top}/targets.json");
    assert_eq!(started.len(), 3, "{started:?}");
    assert_eq!(started[0], format!("4 measure {top}/settings {owner}"));
    assert!(started[1].starts_with(&pair), "{started:?}");
    assert!(
        started[2].starts_with(&compare) && started[2].ends_with(&inputs),
        "{started:?}"
    );
    assert_eq!(fs::read_to_string(dir.join("compared")).unwrap(), PASSING);
    fs::remove_dir_all(dir).unwrap();
}

/// A run that the comparison fails fails the case behind the report's relayed lines, by the
/// comparison's name, its status and the file of its error stream: a worse run. A row of the
/// targets file that the pair program printed no line for fails the case behind the
/// comparison by the row's name, where the comparison ends at status 1 and also where one
/// ends at status 0. CLOSING LINE HELD: a comparison that ends at status 0 fails the case as
/// well where its output does not close with one line that says the run passed: the worse
/// run's report, whose closing line counts one clear row of two; the passing report with a
/// closing line that counts one row, clear, under the record's two, with its closing line
/// twice, with its closing line ahead of its `COMPARE` lines, and with that line cut ahead
/// of its last brace. So does the passing report with a closing line that counts one row
/// under the record's two and two clear, whose `clear` alone is the count of the record's
/// rows, and the passing report with its closing line taken off, which fails by the sentence
/// of a comparison that printed no closing line. Each run states no digest of the owner's, and
/// starts the program with two words.
#[test]
fn a_failed_comparison_and_a_row_the_pair_program_left_out_fail_the_case_behind_the_report() {
    let short = format!("{}\n", PASSING.lines().next().unwrap());
    let failed = "measure-compare ended at exit status: 1; its error stream is ";
    let left_out = "measure-pair printed no line for [\"io2-served.hit-throughput\"]; ";
    // The passing report's `COMPARE` lines and its closing line, laid otherwise.
    let passing = recorded!("passing.out");
    let (rows, closing) = passing.split_at(passing.find("COMPARED ").unwrap());
    let (twice, not_last) = (format!("{passing}{closing}"), format!("{closing}{rows}"));
    let cut = passing.replacen("\"head_lead\": 0}", "\"head_lead\": 0", 1);
    let one_row = passing.replacen("\"rows\": 2, \"clear\": 2", "\"rows\": 1, \"clear\": 1", 1);
    assert!(
        cut != passing && one_row != passing,
        "premise: the closing line changed"
    );
    let rows_off = passing.replacen("\"rows\": 2, \"clear\": 2", "\"rows\": 1, \"clear\": 2", 1);
    assert!(
        rows_off != passing && rows.starts_with("COMPARE ") && !rows.contains("COMPARED "),
        "premise: the closing line's `rows` changed, and the report less its closing line \
         holds its `COMPARE` lines and no closing line"
    );
    let states = |rows: u8, clear: u8| {
        format!(
            "measure-compare's closing line states rows {rows} and clear {clear}, where a run \
             that passes states 2 for each, the count of the record's rows"
        )
    };
    let owes = |lines: u8| {
        format!(
            "measure-compare printed {lines} closing lines, where it owes one, as its last line"
        )
    };
    let runs = [
        (
            recorded!("worse.lines"),
            recorded!("worse.out"),
            1,
            failed.to_owned(),
        ),
        (
            short.as_str(),
            recorded!("short.out"),
            1,
            format!("{left_out}{failed}"),
        ),
        (
            short.as_str(),
            recorded!("passing.out"),
            0,
            format!("{left_out}the comparison passed"),
        ),
        (
            recorded!("worse.lines"),
            recorded!("worse.out"),
            0,
            states(2, 1),
        ),
        (PASSING, one_row.as_str(), 0, states(1, 1)),
        (PASSING, twice.as_str(), 0, owes(2)),
        (PASSING, not_last.as_str(), 0, owes(1)),
        (
            PASSING,
            cut.as_str(),
            0,
            "measure-compare's closing line is no JSON text: ".to_owned(),
        ),
        (PASSING, rows_off.as_str(), 0, states(1, 2)),
        (
            PASSING,
            rows,
            0,
            "measure-compare printed no closing line".to_owned(),
        ),
    ];
    for (lines, report, status, opening) in runs {
        let (pair, compare) = (printing(lines, 0), printing(report, status));
        let bodies: [&str; 3] = [&printing(PROGRAM, 0), &pair, &compare];
        let (dir, ended, relayed, started) = ran(bodies, HELD, ("none", WIDE));
        let said = said(ended);
        assert!(said.starts_with(&opening), "{said}");
        assert_eq!(
            relayed,
            [PROGRAM, lines, report]
                .concat()
                .lines()
                .collect::<Vec<_>>()
        );
        assert_eq!(started.lines().count(), 3, "{started}");
        let program = format!("2 measure {}/settings", dir.display());
        assert_eq!(started.lines().next(), Some(program.as_str()));
        fs::remove_dir_all(dir).unwrap();
    }
}

/// ROWS HELD: the recorded baseline against a targets file of one row more, whose line the
/// pair program prints and the comparison passes over, and against one of one row fewer, each
/// fail ahead of the first child by a sentence that names both lists. An empty object behind
/// the two rows of the targets file, and then one behind the two rows of the record, each
/// fail there as well, by the file and the row's index: the lists of the rows' names are the
/// same set in both scenes, and a build that leaves such a row out of its list passes them.
#[test]
fn a_record_whose_rows_are_not_the_targets_file_s_rows_fails_and_starts_no_child() {
    let more = r#"{"kind": "io2-served", "targets": [
 {"id": "io2-served.hit-latency-p50", "direction": "below", "noise_floor": 0.030},
 {"id": "io2-served.hit-throughput", "direction": "above", "noise_floor": 3000000},
 {"id": "io2-served.miss-latency-p50", "direction": "below", "noise_floor": 0.5}]}"#;
    let fewer = r#"{"kind": "io2-served", "targets": [
 {"id": "io2-served.hit-latency-p50", "direction": "below", "noise_floor": 0.030}]}"#;
    let extra = "MEASURE {\"target\": \"io2-served.miss-latency-p50\", \"value\": 1}\n";
    let pair = printing(&format!("{PASSING}{extra}"), 0);
    let compare = printing(recorded!("passing.out"), 0);
    let bodies: [&str; 3] = [&printing(PROGRAM, 0), &pair, &compare];
    let recorded = "[\"io2-served.hit-latency-p50\", \"io2-served.hit-throughput\"]";
    let runs = [
        (
            more,
            "[\"io2-served.hit-latency-p50\", \"io2-served.hit-throughput\", \
             \"io2-served.miss-latency-p50\"]",
        ),
        (fewer, "[\"io2-served.hit-latency-p50\"]"),
    ];
    for (targets, sealed) in runs {
        let held = (HELD.0, WORKLOAD, targets);
        let (dir, ended, relayed, started) = ran(bodies, held, ("none", WIDE));
        let differ =
            format!("the record's rows name {recorded}, and the targets file's rows name {sealed}");
        assert_eq!(
            (said(ended), relayed.len(), started.as_str()),
            (differ, 0, "")
        );
        fs::remove_dir_all(dir).unwrap();
    }
    let (baseline, targets) = (recorded!("baseline.json"), recorded!("targets.json"));
    let unnamed = [
        (
            "targets.json: targets[2] holds no text id",
            baseline.to_owned(),
            targets.replacen("3000000}", "3000000},\n  {}", 1),
        ),
        (
            "baseline.json: rows[2] holds no text target",
            baseline.replacen("2750000}]", "2750000}, {}]", 1),
            targets.to_owned(),
        ),
    ];
    for (row, record, sealed) in unnamed {
        let files = (record.as_str(), sealed.as_str());
        assert_ne!(files, (baseline, targets), "premise: a file gained the row");
        let held = (Some(files.0), WORKLOAD, files.1);
        let (dir, ended, relayed, started) = ran(bodies, held, ("none", WIDE));
        let unnamed = format!("{}/{row}", dir.display());
        assert_eq!(
            (said(ended), relayed.len(), started.as_str()),
            (unnamed, 0, "")
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

/// WORKLOAD HELD: a run whose workload file has another SHA-256 than the record states, and
/// a run with no record, each fail ahead of the first child, the first with both digests.
#[test]
fn a_run_of_another_workload_or_with_no_record_fails_and_starts_no_child() {
    let (pair, compare) = (printing(PASSING, 0), printing(recorded!("passing.out"), 0));
    let bodies: [&str; 3] = [&printing(PROGRAM, 0), &pair, &compare];
    let other = (HELD.0, "{\"kind\": \"io2\"}\n", HELD.2);
    let (dir, ended, relayed, started) = ran(bodies, other, ("none", WIDE));
    let differ = "the workload file's SHA-256 is \
                  c8fbef0bc32b468f059b3fd688715950efebb5d5cfdcbdafe1ecb4420a36b399, and the record \
                  states 262ce707e4201d3b965dec504476678d4067674cc2aa451c4b7af2111a849f6a";
    assert_eq!(
        (said(ended).as_str(), relayed.len(), started.as_str()),
        (differ, 0, "")
    );
    fs::remove_dir_all(dir).unwrap();
    let (dir, ended, relayed, started) = ran(bodies, (None, WORKLOAD, HELD.2), ("none", WIDE));
    let (said, absent) = (
        said(ended),
        format!("{}/baseline.json: No such file", dir.display()),
    );
    assert!(said.starts_with(&absent), "{said}");
    assert_eq!((relayed.len(), started.as_str()), (0, ""));
    fs::remove_dir_all(dir).unwrap();
}

/// NO ERROR STREAM RELAYED: a program that ends at status 2 with a path on its error stream
/// fails the case by its name, its status and the file of its error stream, which holds the
/// sentence at mode 0600; no relayed line and no word of the failure holds the path, and no
/// later child starts. A program that ends at status 0 with its three `statuses` lines and
/// no digest line fails the case as well, ahead of the pair program.
#[test]
fn a_program_s_error_stream_reaches_no_line_of_the_case_and_a_missing_digest_line_fails_it() {
    let sentence = "the hosted client did not start: /secret/mappings";
    let noted = "echo \"$# $*\" >> \"${0%/*}/started\"\necho 'statuses load {}'\n";
    let program = format!("{noted}echo '{sentence}' >&2\nexit 2\n");
    let (pair, compare) = (printing(PASSING, 0), printing("", 0));
    let (dir, ended, relayed, started) = ran([&program, &pair, &compare], HELD, ("none", WIDE));
    let files = fs::read_dir(dir.join("files")).unwrap();
    let files: Vec<PathBuf> = files.map(|entry| entry.unwrap().path()).collect();
    let [file] = &files[..] else {
        panic!("the directory holds other entries than the one error stream: {files:?}");
    };
    let ended_at = "kestrike-end-to-end ended at exit status: 2; its error stream is";
    let failure = format!("{ended_at} {}", file.display());
    assert_eq!(
        (said(ended), relayed),
        (failure, vec!["statuses load {}".to_owned()])
    );
    assert_eq!(fs::read_to_string(file).unwrap(), format!("{sentence}\n"));
    let mode = std::os::unix::fs::MetadataExt::mode(&fs::metadata(file).unwrap());
    assert_eq!((mode & 0o7777, started.lines().count()), (0o600, 1));
    fs::remove_dir_all(dir).unwrap();

    let undigested = printing(&PROGRAM[..PROGRAM.find("samples").unwrap()], 0);
    let (dir, ended, relayed, started) = ran([&undigested, &pair, &compare], HELD, ("none", WIDE));
    let owed = "kestrike-end-to-end printed 3 statuses lines and 0 digest lines, where it owes \
                three and one";
    assert_eq!(
        (said(ended).as_str(), relayed.len(), started.lines().count()),
        (owed, 3, 1)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// NO SIGNAL TO THE PROGRAM: a program past its share fails the case with its process number
/// and still runs, until this case ends it, and no later child starts; a tool past its share
/// fails the case with its process number and the reap of a child that signal 9 ended. (The
/// case rejects a build that reaps the tool at another status and names its error file with
/// the words `unix_wait_status(9)`.)
#[test]
fn a_program_past_its_share_is_left_standing_and_a_tool_past_its_share_is_gone() {
    let (program, lines, nothing) = (printing(PROGRAM, 0), printing(PASSING, 0), printing("", 0));
    let shares = ("none", [300, 120_000, 120_000]);
    let (dir, ended, _, started) = ran([STAYING, &lines, &nothing], HELD, shares);
    let failed = ended.expect_err("the run fails");
    let mut standing = failed.standing.expect("the program is handed back");
    let numbered = format!(
        "kestrike-end-to-end, process {}, did not end inside",
        standing.id()
    );
    assert!(failed.said.starts_with(&numbered), "{}", failed.said);
    assert!(
        matches!(standing.try_wait(), Ok(None)),
        "the program still runs"
    );
    assert!(!started.contains("measure-pair"), "{started}");
    standing.kill().and_then(|()| standing.wait()).unwrap();
    fs::remove_dir_all(dir).unwrap();

    let shares = ("none", [120_000, 300, 120_000]);
    let (dir, ended, _, started) = ran([&program, STAYING, &nothing], HELD, shares);
    let failed = ended.expect_err("the run fails");
    assert!(failed.standing.is_none(), "a tool is not handed back");
    let numbered = failed.said.strip_prefix("measure-pair, process ");
    let (_, rest) = numbered
        .and_then(|rest| rest.split_once(", "))
        .expect(&failed.said);
    let killed = "did not end inside its share of 300ms and was killed, Ok(";
    // The reap is read ahead of the words on the error stream: the path behind them can hold
    // any text.
    let (reaped, _) = rest
        .split_once("; its error stream is ")
        .expect(&failed.said);
    assert!(reaped.starts_with(killed), "{}", failed.said);
    assert!(reaped.contains("unix_wait_status(9)"), "{}", failed.said);
    assert!(!started.contains("measure-compare"), "{started}");
    fs::remove_dir_all(dir).unwrap();
}

/// A line that the relay refuses fails the case while the case holds the child. A pair
/// program that prints its lines and stays, under a relay that refuses the first of them,
/// fails the case by the tool's name, its process number, the relay's error and the reap of a
/// child that signal 9 ended, and no comparison starts. A program that prints its lines and
/// stays, under a relay that refuses its first line, fails the case with its process number
/// and the relay's error, is handed back and still runs, until this case ends it.
#[test]
fn a_line_that_the_relay_refuses_fails_the_case_which_reaps_a_tool_and_hands_the_program_back() {
    let staying = |lines: &str| printing_then(lines, "exec sleep 60\n");
    let (program, nothing) = (printing(PROGRAM, 0), printing("", 0));
    let shares = WIDE.map(Duration::from_millis);
    let refusing = |opening: &'static str| {
        move |line: &str| match line.starts_with(opening) {
            true => Err(io::Error::other("the stream is full")),
            false => Ok(()),
        }
    };
    let refused = "printed a line that the case's relay refused (the stream is full) and";
    let (dir, inputs) = laid([&program, &staying(PASSING), &nothing], HELD, "none");
    let failed = held(&inputs, shares, &mut refusing("MEASURE ")).expect_err("the run fails");
    assert!(failed.standing.is_none(), "a tool is not handed back");
    let numbered = failed.said.strip_prefix("measure-pair, process ");
    let (_, rest) = numbered
        .and_then(|rest| rest.split_once(", "))
        .expect(&failed.said);
    // The reap is read ahead of the words on the error stream: the path behind them can hold
    // any text.
    let (reaped, _) = rest
        .split_once("; its error stream is ")
        .expect(&failed.said);
    let killed = format!("{refused} was killed, Ok(");
    assert!(reaped.starts_with(&killed), "{}", failed.said);
    assert!(reaped.contains("unix_wait_status(9)"), "{}", failed.said);
    let started = fs::read_to_string(dir.join("started")).unwrap();
    assert_eq!(started.lines().count(), 2, "{started}");
    assert!(!started.contains("measure-compare"), "{started}");
    fs::remove_dir_all(dir).unwrap();

    let (dir, inputs) = laid([&staying(PROGRAM), &nothing, &nothing], HELD, "none");
    let failed = held(&inputs, shares, &mut refusing("statuses ")).expect_err("the run fails");
    let mut standing = failed.standing.expect("the program is handed back");
    let numbered = format!(
        "kestrike-end-to-end, process {}, {refused} is left standing; its error stream is ",
        standing.id()
    );
    assert!(failed.said.starts_with(&numbered), "{}", failed.said);
    assert!(
        matches!(standing.try_wait(), Ok(None)),
        "the program still runs"
    );
    let started = fs::read_to_string(dir.join("started")).unwrap();
    assert_eq!(started.lines().count(), 1, "{started}");
    standing.kill().and_then(|()| standing.wait()).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

/// The client case's relay, [`relay_to`], writes the line and one line feed through the
/// writer it is given, and nothing else, and hands back a write that the writer refuses:
/// over `/dev/full`, whose every write the system refuses for want of space, the system's
/// error of that refusal, and over a buffer of no byte, which takes none and reports no
/// error, the error of a line that is not written whole. A relay that drops the result of
/// its write answers both as done, and the client case then passes a run whose lines reached
/// no stream.
#[test]
fn the_client_case_s_relay_writes_its_line_and_hands_back_a_write_that_its_stream_refuses() {
    let mut taken = Vec::new();
    relay_to(&mut taken, "COMPARED {}").expect("a vector takes the line");
    assert_eq!(taken, b"COMPARED {}\n");
    let full = OpenOptions::new().write(true).open("/dev/full");
    let mut full = full.expect("the host has the full device");
    let refused = relay_to(&mut full, "COMPARED {}").expect_err("the full device takes no line");
    assert_eq!(refused.raw_os_error(), Some(libc::ENOSPC), "{refused}");
    let mut none: &mut [u8] = &mut [];
    let refused = relay_to(&mut none, "COMPARED {}").expect_err("a buffer of no byte takes none");
    assert_eq!(refused.kind(), io::ErrorKind::WriteZero, "{refused}");
}

/// WHOLE TRANSCRIPT: a pair program that prints its lines and then a line that is no UTF-8
/// text, and ends at status 0, fails the case by its name, its process number, the read's
/// error and the reap of the tool behind the lines ahead of the cut, and no comparison starts,
/// though the comparison's stand-in would pass. A program that prints its lines and such a
/// line and stays fails the case the same way, is handed back, still runs and holds its pipe,
/// until this case ends it. A program that ended at status 3 ahead of such a line fails the
/// case by its name, its process number, the read's error and that status, with no word of a
/// program that stands, and is not handed back. Its end is certain ahead of the line: a
/// second process holds the program's pipe and prints the line only once the program's entry
/// under `/proc` reads as a zombie, the state of a child that has ended and waits for its
/// reap, in which a look at its status gives the status. (The case rejects a build whose
/// reading thread drops its last message, and a build that looks at no status of a program
/// and calls one that has ended left standing. A build that ends the program or closes its
/// pipe is answered by the second scene's construction, which looks at the program's status
/// and at its pipe; no run showed it.)
#[test]
fn a_transcript_cut_at_a_line_that_is_no_text_fails_the_case_and_starts_no_later_child() {
    let (program, report) = (printing(PROGRAM, 0), printing(recorded!("passing.out"), 0));
    let cut = printing_then(PASSING, &format!("{NO_TEXT}exit 0\n"));
    let (dir, ended, relayed, started) = ran([&program, &cut, &report], HELD, ("none", WIDE));
    let said = said(ended);
    let numbered = said.strip_prefix("measure-pair, process ");
    let (_, rest) = numbered
        .and_then(|rest| rest.split_once(", "))
        .expect(&said);
    let broke = "broke the read of its standard output (stream did not contain valid UTF-8) and \
                 was killed, Ok(";
    assert!(rest.starts_with(broke), "{said}");
    assert_eq!(
        relayed,
        [PROGRAM, PASSING].concat().lines().collect::<Vec<_>>()
    );
    assert_eq!(started.lines().count(), 2, "{started}");
    fs::remove_dir_all(dir).unwrap();

    let staying = printing_then(PROGRAM, &format!("{NO_TEXT}exec sleep 60\n"));
    let (dir, ended, relayed, started) = ran([&staying, &cut, &report], HELD, ("none", WIDE));
    let failed = ended.expect_err("the run fails");
    let mut standing = failed.standing.expect("the program is handed back");
    let broke = format!(
        "kestrike-end-to-end, process {}, broke the read of its standard output (stream did not \
         contain valid UTF-8) and is left standing; its error stream is ",
        standing.id()
    );
    assert!(failed.said.starts_with(&broke), "{}", failed.said);
    assert!(
        matches!(standing.try_wait(), Ok(None)),
        "the program still runs"
    );
    assert!(standing.stdout.is_some(), "the program holds its pipe");
    assert_eq!((relayed.len(), started.lines().count()), (4, 1));
    standing.kill().and_then(|()| standing.wait()).unwrap();
    fs::remove_dir_all(dir).unwrap();

    // The program's shell starts a second process on its pipe and ends at status 3. That
    // process prints the line once the program's entry under `/proc` reads as a zombie: the
    // program has then ended and waits for its reap, so the look at its status gives it.
    let gone = "(until grep -q zombie \"/proc/$$/status\" 2>/dev/null || ! [ -d \"/proc/$$\" ]\n\
                do :; done\n";
    let ended_first = printing_then(PROGRAM, &format!("{gone}{NO_TEXT}) &\nexit 3\n"));
    let (dir, ended, relayed, started) = ran([&ended_first, &cut, &report], HELD, ("none", WIDE));
    let failed = ended.expect_err("the run fails");
    let numbered = failed.said.strip_prefix("kestrike-end-to-end, process ");
    let (_, rest) = numbered
        .and_then(|rest| rest.split_once(", "))
        .expect(&failed.said);
    let (cause, _) = rest
        .split_once("; its error stream is ")
        .expect(&failed.said);
    let broke = "broke the read of its standard output (stream did not contain valid UTF-8) and \
                 has ended at exit status: 3";
    assert_eq!(cause, broke, "{}", failed.said);
    assert!(
        failed.standing.is_none(),
        "a program that has ended is not handed back"
    );
    assert_eq!((relayed.len(), started.lines().count()), (4, 1));
    fs::remove_dir_all(dir).unwrap();
}

/// INPUTS HELD: a workload file that is a link to `/dev/null` fails the case ahead of its
/// first child by the open's error, where the record states the SHA-256 of no bytes, which a
/// read of that device gives; a targets file and a record of one byte more than the bound
/// each fail it by the bound; and a targets file of exactly the bound passes. (The case
/// rejects a build that reads the three files by `fs::read`.)
#[test]
fn an_input_of_another_kind_or_past_the_bound_fails_ahead_of_the_first_child() {
    let (pair, compare) = (printing(PASSING, 0), printing(recorded!("passing.out"), 0));
    let bodies: [&str; 3] = [&printing(PROGRAM, 0), &pair, &compare];
    let (baseline, targets) = (recorded!("baseline.json"), recorded!("targets.json"));
    let stated = "262ce707e4201d3b965dec504476678d4067674cc2aa451c4b7af2111a849f6a";
    let of_no_bytes = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let record = baseline.replace(stated, of_no_bytes);
    assert_ne!(record, baseline, "the record states the other digest");
    let (dir, inputs) = laid(bodies, (Some(&record), WORKLOAD, targets), "none");
    let workload = dir.join("workload.json");
    fs::remove_file(&workload).unwrap();
    std::os::unix::fs::symlink("/dev/null", &workload).unwrap();
    let (ended, relayed, started) = run(&dir, &inputs, WIDE);
    let another = format!(
        "{}: invalid input parameter, where the case reads a regular file",
        workload.display()
    );
    assert_eq!(
        (said(ended), relayed.len(), started.as_str()),
        (another, 0, "")
    );
    fs::remove_dir_all(dir).unwrap();

    // Spaces behind a JSON text leave it the same value, so the bound alone judges each file.
    let filled = |text: &str, bytes: usize| format!("{text}{}", " ".repeat(bytes - text.len()));
    let (targets_past, record_past) = (filled(targets, 1_048_577), filled(baseline, 1_048_577));
    let runs = [
        ("targets.json", baseline, targets_past.as_str()),
        ("baseline.json", record_past.as_str(), targets),
    ];
    for (name, record, sealed) in runs {
        let files = (Some(record), WORKLOAD, sealed);
        let (dir, ended, relayed, started) = ran(bodies, files, ("none", WIDE));
        let more = format!("{}/{name}: holds more than 1048576 bytes", dir.display());
        assert_eq!(
            (said(ended), relayed.len(), started.as_str()),
            (more, 0, "")
        );
        fs::remove_dir_all(dir).unwrap();
    }
    let whole = filled(targets, 1_048_576);
    let (dir, ended, _, started) = ran(bodies, (HELD.0, WORKLOAD, &whole), ("none", WIDE));
    assert!(ended.is_ok(), "{}", said(ended));
    assert_eq!(started.lines().count(), 3, "{started}");
    fs::remove_dir_all(dir).unwrap();
}

/// INPUTS HELD: a run whose pair program appends one space to the workload file, to the
/// record or to the targets file starts its three children, relays the comparison's report
/// and fails behind it by a sentence that names that file. So does a run whose comparison,
/// behind its report's closing line and ahead of the end of its output, moves a new file of
/// the same length and other bytes over one of the three. Where the comparison of a run with
/// an appended space ends at status 1, the comparison's own sentence stands. (The case
/// rejects a build with the second read left out, a build whose second read compares lengths,
/// and a build that makes its three second reads ahead of the comparison's start and leaves
/// the compare in its place. The scenes do not tell a second read at the end of the
/// comparison's output from one behind its exit. Two builds are answered by a scene's
/// construction, and no run showed either: a second read through the descriptors of the
/// first read, by the new file that the second scene moves over the path, and a second read
/// that hides the comparison's word, by the last run.)
#[test]
fn an_input_replaced_during_the_run_fails_the_case_behind_the_comparison() {
    let (program, report) = (printing(PROGRAM, 0), recorded!("passing.out"));
    let appending = |name: &str| {
        let lines = printing(PASSING, 0);
        format!("printf ' ' >> \"${{0%/*}}/{name}\"\n{lines}")
    };
    // Behind the report and ahead of its exit the stand-in lays a new file beside the input,
    // the input's bytes with a space for each line feed, and moves it over the input.
    let moving = |name: &str| {
        let (new, old) = (
            format!("\"${{0%/*}}/{name}.new\""),
            format!("\"${{0%/*}}/{name}\""),
        );
        let moved = format!("tr '\\n' ' ' < {old} > {new}\nmv {new} {old}\nexit 0\n");
        printing_then(report, &moved)
    };
    let files = [
        ("workload.json", WORKLOAD),
        ("baseline.json", recorded!("baseline.json")),
        ("targets.json", recorded!("targets.json")),
    ];
    for (name, text) in files {
        let scenes = [
            (appending(name), printing(report, 0), text.len() + 1),
            (printing(PASSING, 0), moving(name), text.len()),
        ];
        for (pair, compare, bytes) in scenes {
            let bodies: [&str; 3] = [&program, &pair, &compare];
            let (dir, ended, relayed, started) = ran(bodies, HELD, ("none", WIDE));
            let replaced = format!(
                "{}/{name}: its SHA-256 is not the one that the case read ahead of its first child",
                dir.display()
            );
            assert_eq!(said(ended), replaced);
            assert_eq!(
                relayed,
                [PROGRAM, PASSING, report]
                    .concat()
                    .lines()
                    .collect::<Vec<_>>()
            );
            assert_eq!(started.lines().count(), 3, "{started}");
            let left = fs::read(dir.join(name)).unwrap();
            assert_eq!(left.len(), bytes, "the bytes that the run left of {name}");
            fs::remove_dir_all(dir).unwrap();
        }
    }
    let (pair, compare) = (appending("targets.json"), printing(report, 1));
    let (dir, ended, _, started) = ran([&program, &pair, &compare], HELD, ("none", WIDE));
    let said = said(ended);
    let failed = "measure-compare ended at exit status: 1; its error stream is ";
    assert!(said.starts_with(failed), "{said}");
    assert_eq!(started.lines().count(), 3, "{started}");
    fs::remove_dir_all(dir).unwrap();
}

/// WHOLE TRANSCRIPT: a pair program whose lines and one further line hold 1,048,576 bytes in
/// all passes the run, and each line is relayed; with one byte more in that line the case
/// fails by the pair program's name, its process number, the bound and the reap of the tool,
/// relays no part of the line that crosses the bound and starts no comparison. A pair program
/// that prints behind its lines bytes with no line end, up to one byte past the bound, and
/// then stays with its pipe open fails the case by the same cause and by the reap of a child
/// that signal 9 ended; the case holds that scene to no time. (The case rejects a build whose
/// reading thread drops its last message, a build whose reader takes `u64::MAX` bytes, a
/// build whose reader takes whole lines and counts behind them, and a build that reaps the
/// tool at another status and names its error file with the words `unix_wait_status(9)`.)
#[test]
fn a_transcript_past_its_bound_fails_the_case_by_the_child_s_name_and_the_bound() {
    let (program, report) = (printing(PROGRAM, 0), recorded!("passing.out"));
    let compare = printing(report, 0);
    // The further line holds what the pair program's lines and its own line feed leave.
    let fitting = 1_048_576 - PASSING.len() - 1;
    let long = |bytes: usize| {
        let line = format!("head -c {bytes} /dev/zero | tr '\\0' x\necho\nexit 0\n");
        printing_then(PASSING, &line)
    };
    let pair = long(fitting);
    let (dir, ended, relayed, started) = ran([&program, &pair, &compare], HELD, ("none", WIDE));
    assert!(ended.is_ok(), "{}", said(ended));
    let bytes = relayed.iter().map(|line| line.len() + 1).sum::<usize>();
    assert_eq!(bytes, PROGRAM.len() + 1_048_576 + report.len());
    assert_eq!(started.lines().count(), 3, "{started}");
    fs::remove_dir_all(dir).unwrap();

    // One byte more in the further line, behind which the stand-in ends; and bytes with no
    // line end that bring the transcript one byte past the bound, behind which the stand-in
    // stays, its pipe open, past its share.
    let open = format!(
        "head -c {} /dev/zero | tr '\\0' x\nexec sleep 60\n",
        fitting + 2
    );
    let scenes = [
        (long(fitting + 1), WIDE, "Ok("),
        (
            printing_then(PASSING, &open),
            [120_000, 20_000, 120_000],
            "unix_wait_status(9)",
        ),
    ];
    for (pair, shares, reap) in scenes {
        let bodies: [&str; 3] = [&program, &pair, &compare];
        let (dir, ended, relayed, started) = ran(bodies, HELD, ("none", shares));
        let said = said(ended);
        let numbered = said.strip_prefix("measure-pair, process ");
        let (_, rest) = numbered
            .and_then(|rest| rest.split_once(", "))
            .expect(&said);
        let more = "printed more than 1048576 bytes and was killed, Ok(";
        // The reap is read ahead of the words on the error stream: the path behind them can
        // hold any text.
        let (reaped, _) = rest.split_once("; its error stream is ").expect(&said);
        assert!(reaped.starts_with(more) && reaped.contains(reap), "{said}");
        assert_eq!(
            relayed,
            [PROGRAM, PASSING].concat().lines().collect::<Vec<_>>()
        );
        assert_eq!(started.lines().count(), 2, "{started}");
        fs::remove_dir_all(dir).unwrap();
    }
}

/// The manifest's profile gives the case a deadline above the sum of its three shares, and
/// names as the case's inputs the variables that the case reads, in their order.
#[test]
fn the_manifest_s_deadline_holds_the_three_shares_and_its_inputs_are_the_case_s() {
    let manifest = include_str!("../../../../../scripts/hardware-profiles.json");
    let manifest: serde_json::Value = serde_json::from_str(manifest).unwrap();
    let case = &manifest["profiles"]["end-to-end"]["roles"]["client"]["cases"][0];
    let id = "the_client_holds_a_measured_run_against_the_baseline";
    assert_eq!(
        case["id"],
        format!("net::host_pair_tests::end_to_end::{id}")
    );
    let (shares, deadline) = (SHARES.iter().sum::<u64>(), case["deadline"].as_u64());
    assert!(
        deadline.is_some_and(|deadline| shares < deadline),
        "{shares} and {deadline:?}"
    );
    let names = INPUTS
        .split(' ')
        .map(|name| format!("KESTRIKE_END_TO_END_{name}"));
    assert_eq!(case["inputs"], serde_json::json!(names.collect::<Vec<_>>()));
}
