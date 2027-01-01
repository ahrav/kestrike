//! Each stand-in writer case runs in a restarted test executable.

mod cases {
    use std::fs::{self, File};
    use std::io::{self, Write};
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    use super::super::beside::{STOPS_AT_ITS_OPEN, install_beside_with, stopped_at_its_open};
    use super::super::{Holder, Start, bounded, install_beside, started_again};
    use crate::process_support::report;
    use crate::stand_in::{LIMIT, executable, install, install_with, waitable};

    /// The cases identify a run of the stand-in by its exit code 7.
    const TEXT: &str = "#!/bin/sh\nexit 7\n";

    /// The longest run of a case's restarted test executable.
    const RESTART: Duration = Duration::from_secs(300);

    fn start(file: &Path) -> io::Result<ExitStatus> {
        Command::new(file)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    }

    fn shown(started: io::Result<ExitStatus>) -> Result<Option<i32>, Option<i32>> {
        started
            .map(|status| status.code())
            .map_err(|error| error.raw_os_error())
    }

    fn refusal(ended: std::thread::Result<()>) -> String {
        let payload = ended.expect_err("the writer panics");
        let message = payload.downcast_ref::<String>();
        message
            .expect("the panic carries a formatted message")
            .clone()
    }

    fn absent(path: &Path) -> bool {
        fs::symlink_metadata(path)
            .map_err(|error| error.kind())
            .err()
            == Some(io::ErrorKind::NotFound)
    }

    fn written(path: &Path) {
        let found = fs::symlink_metadata(path).expect("the file stands");
        assert!(found.is_file(), "{}", path.display());
        assert_eq!(found.permissions().mode() & 0o7777, 0o755);
        assert_eq!(fs::read_to_string(path).expect("the file reads"), TEXT);
    }

    /// The start directory's name identifies `arm` to the restarted process.
    fn restarted(case: &str, variable: &str, arm: &str, options: &[&str]) {
        let mut command = Command::new("/usr/bin/env");
        command
            .args(options)
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", case, "--nocapture", "--test-threads", "1"]);
        let start = Start::named(&mut command, variable, arm);
        let limit = if case == DIAGNOSTIC {
            Duration::from_secs(30)
        } else {
            RESTART
        };
        let output = bounded(command, limit);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let shown = format!(
            "{arm}: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{shown}");
        assert!(stdout.contains("1 passed"), "{shown}");
        assert!(start.taken(), "{shown}");
    }

    fn arm(place: &Path) -> &str {
        let name = place.file_name().and_then(std::ffi::OsStr::to_str);
        name.expect("the directory is named by the arm")
    }

    fn window(place: &Path) {
        let here = place.join("written-here");
        let mut file = File::create(&here).expect("the file opens");
        file.write_all(TEXT.as_bytes())
            .expect("the text is written");
        let holder = Holder::forked();
        drop(file);
        fs::set_permissions(&here, fs::Permissions::from_mode(0o755))
            .expect("the file is made executable");
        let busy = shown(start(&here));
        holder.released();
        assert_ne!(
            busy,
            Ok(Some(7)),
            "this kernel starts a file that is held open for writing, so the case cannot show \
             the window"
        );
        assert_eq!(busy, Err(Some(libc::ETXTBSY)));
        assert_eq!(
            shown(start(&here)),
            Ok(Some(7)),
            "the same file starts once the holder has ended"
        );

        let by_child = place.join("written-by-the-child");
        let mut holder = None;
        install_beside(&by_child, TEXT.as_bytes(), 0o755, || {
            holder = Some(Holder::forked())
        })
        .expect("the writer installs the fixture");
        written(&by_child);
        let free = shown(start(&by_child));
        holder.expect("the holder is forked").released();
        assert_eq!(free, Ok(Some(7)));
    }

    const WINDOW: &str = "restart::writer::cases::a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote";
    const WINDOW_AT: &str = "KESTRIKE_TOOLS_WRITER_WINDOW";

    #[test]
    fn a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote() {
        match started_again(WINDOW_AT) {
            Some(place) => window(&place),
            None => restarted(WINDOW, WINDOW_AT, "window", &[]),
        }
    }

    fn unstepped() {
        panic!("a step ran beside a writer that stood away from its open");
    }

    fn away(place: &Path) {
        let file = place.join("stand-in");
        let refused = |script: &str, limit: Duration| {
            let refused = install_beside_with(&file, b"", 0o755, script, limit, unstepped);
            let error = refused.expect_err("the writer stands away from its open");
            assert!(childless(), "{script}: the refused writer is reaped");
            assert!(
                absent(&file),
                "{script}: the refused writer published no file"
            );
            assert_eq!(fs::read_dir(place).unwrap().count(), 0, "{script}");
            error
        };
        let ended = refused("exit 7", LIMIT);
        let exited = libc::CLD_EXITED;
        assert_eq!(
            ended.to_string(),
            format!("the writer ended ahead of its stop: code {exited}, status 7")
        );
        let (killed, signal) = (libc::CLD_KILLED, libc::SIGKILL);
        assert_eq!(
            refused("kill -KILL $$", LIMIT).to_string(),
            format!("the writer ended ahead of its stop: code {killed}, status {signal}")
        );
        let elsewhere = "the stopped writer's standard output is ";
        let rows = [
            ("kill -STOP $$", "/dev/null"),
            ("exec >> input; kill -STOP $$", "/input"),
            (
                ": > executable; exec 1< executable; kill -STOP $$",
                "/executable",
            ),
        ];
        for (script, output) in rows {
            let text = refused(script, LIMIT).to_string();
            let named = text.strip_prefix(elsewhere).and_then(|rest| {
                let (path, flags) = rest.split_once(" with the flags ")?;
                path.ends_with(output).then_some(flags)
            });
            let flags = named.unwrap_or_else(|| panic!("{script}: {text}"));
            assert!(flags.starts_with("Some("), "{script}: {text}");
        }
        let limit = Duration::from_millis(300);
        let began = Instant::now();
        let late = refused("exec /bin/sleep 30", limit);
        let took = began.elapsed();
        assert!(took >= limit && took < LIMIT, "{took:?}");
        assert_eq!(late.kind(), io::ErrorKind::TimedOut, "{late}");
        assert_eq!(late.to_string(), "the writer ran 300ms without its stop");
        let first = Instant::now();
        let readings = [Duration::ZERO, limit, limit + Duration::from_nanos(1)];
        let mut read = 0;
        let scripted = install_with(&file, b"", 0o755, "exec /bin/sleep 30", LIMIT, |child| {
            stopped_at_its_open(child, limit, || {
                let past = readings.get(read).copied();
                read += 1;
                first + past.unwrap_or(Duration::from_secs(3600))
            })
        })
        .expect_err("a writer that runs on is refused on the scripted clock");
        assert_eq!(
            read, 3,
            "a reading at the limit waits, and the first reading past the limit refuses"
        );
        assert_eq!(scripted.kind(), io::ErrorKind::TimedOut, "{scripted}");
        assert_eq!(scripted.to_string(), late.to_string());
        assert!(
            childless(),
            "the writer refused on the scripted clock is reaped"
        );
        assert!(absent(&file), "that writer published no file");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        // The writer waits at a FIFO behind its open of the staged file. The clock's second
        // reading lets the writer go, waits for its stop, which `NOWAIT` leaves for the look,
        // and passes the limit, so the look behind that reading finds the writer stopped.
        let release = fifo(place);
        let waits = format!(
            "set -C; umask 077; exec > executable; : < {}; kill -STOP $$; exec /bin/cat",
            super::super::shell_word(&release)
        );
        let mut read = 0;
        install_with(&file, TEXT.as_bytes(), 0o755, &waits, LIMIT, |child| {
            use rustix::process::{Signal, WaitId, WaitIdOptions, kill_process, waitid};
            let writer = rustix::process::Pid::from_child(child);
            stopped_at_its_open(child, limit, || {
                read += 1;
                if read < 2 {
                    return first;
                }
                if read == 2 {
                    let go = File::options().write(true).open(&release);
                    drop(go.expect("the writer holds the FIFO's other end"));
                    let asked =
                        WaitIdOptions::STOPPED | WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
                    rustix::io::retry_on_intr(|| waitid(WaitId::Pid(writer), asked))
                        .expect("the writer is waited for");
                }
                first + limit + Duration::from_nanos(1)
            })?;
            kill_process(writer, Signal::CONT).map_err(io::Error::from)
        })
        .expect("a writer that stops inside the reading past the limit is found stopped");
        assert_eq!(
            read, 2,
            "the look behind the reading past the limit ends the wait"
        );
        written(&file);
        fs::remove_file(&file).unwrap();
        fs::remove_file(&release).unwrap();
        assert!(childless());
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let copies = "set -C; umask 077; exec /bin/cat > executable";
        let copied = format!("the writer ended ahead of its stop: code {exited}, status 0");
        assert_eq!(refused(copies, LIMIT).to_string(), copied);
        let kept = place.join("kept");
        fs::write(&kept, b"kept").unwrap();
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o640)).unwrap();
        let before = fs::metadata(&kept).unwrap();
        let over = install_beside_with(&kept, TEXT.as_bytes(), 0o755, copies, LIMIT, unstepped);
        assert_eq!(
            over.expect_err("the writer never stops").to_string(),
            copied
        );
        let after = fs::metadata(&kept).unwrap();
        assert_eq!((after.ino(), after.mode()), (before.ino(), before.mode()));
        assert_eq!(fs::read(&kept).unwrap(), b"kept");
        fs::remove_file(&kept).unwrap();
        assert!(childless(), "the writer over a kept file is reaped");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let mut reaped = None;
        let lost = install_with(&file, b"", 0o755, "exit 0", LIMIT, |child| {
            let writer = rustix::process::Pid::from_child(child);
            let waited = rustix::io::retry_on_intr(|| {
                rustix::process::waitpid(Some(writer), rustix::process::WaitOptions::empty())
            });
            reaped = Some(waited.is_ok_and(|ended| ended.is_some()));
            stopped_at_its_open(child, LIMIT, Instant::now)
        })
        .expect_err("the look at a reaped writer fails");
        assert_eq!(
            reaped,
            Some(true),
            "the case reaped the writer ahead of the look"
        );
        assert_eq!(lost.raw_os_error(), Some(libc::ECHILD), "{lost}");
        assert!(childless());
        assert!(absent(&file), "a lost writer publishes no file");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let mut left = None;
        let exits = install_with(&file, b"", 0o755, "exit 7", LIMIT, |child| {
            let refused = stopped_at_its_open(child, LIMIT, Instant::now);
            let look = report(child.id(), libc::WEXITED | libc::WNOWAIT);
            left = Some(look.map_err(|error| error.raw_os_error()));
            refused
        })
        .expect_err("a writer that exits is refused");
        assert_eq!(
            left,
            Some(Ok(Some((exited, 7)))),
            "the look keeps the exit waitable"
        );
        assert_eq!(exits.to_string(), ended.to_string());
        assert!(childless());
        assert!(absent(&file), "a writer that exits publishes no file");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let mut kept = None;
        install_with(
            &file,
            TEXT.as_bytes(),
            0o755,
            STOPS_AT_ITS_OPEN,
            LIMIT,
            |child| {
                stopped_at_its_open(child, LIMIT, Instant::now)?;
                let look = report(child.id(), libc::WSTOPPED | libc::WNOWAIT);
                kept = Some(look.map_err(|error| error.raw_os_error()));
                let writer = rustix::process::Pid::from_child(child);
                rustix::process::kill_process(writer, rustix::process::Signal::CONT)
                    .map_err(io::Error::from)
            },
        )
        .expect("a writer stopped at its open installs the file");
        assert_eq!(
            kept,
            Some(Ok(Some((libc::CLD_STOPPED, libc::SIGSTOP)))),
            "the look keeps the stop waitable"
        );
        written(&file);
        fs::remove_file(&file).unwrap();
        assert!(childless());
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let mut other = Command::new("/bin/sh")
            .args(["-c", "exit 3"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("another child starts");
        let exit = libc::WEXITED | libc::WNOWAIT;
        let began = Instant::now();
        let mut look = report(other.id(), exit);
        while matches!(look, Ok(None)) && began.elapsed() < LIMIT {
            std::thread::sleep(Duration::from_millis(2));
            look = report(other.id(), exit);
        }
        if !matches!(look, Ok(Some((libc::CLD_EXITED, 3)))) {
            let killed = other.kill();
            let reaped = shown(other.wait());
            panic!("another child exits 3: {look:?}; kill {killed:?}, reap {reaped:?}");
        }
        let installed = install_beside(&file, TEXT.as_bytes(), 0o755, || {});
        let ended = shown(other.wait());
        installed.expect("the stop wait reads its own writer beside another child's exit");
        assert_eq!(ended, Ok(Some(3)), "the other child's exit stays waitable");
        written(&file);
        fs::remove_file(&file).unwrap();
        assert!(childless());
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);
    }

    const AWAY: &str = "restart::writer::cases::a_writer_that_ends_runs_on_or_stops_away_from_its_open_is_refused_with_no_step_beside_it";
    const AWAY_AT: &str = "KESTRIKE_TOOLS_WRITER_AWAY";

    /// `install_beside` runs its step only beside a writer that is stopped with the staged file as
    /// its standard output, open for writing. A writer that exits, one that stops on the null
    /// device, on another file or on the staged file open for reading, and one that runs past the
    /// limit each cause `install_beside_with` to return an error identifying the failed condition.
    /// On a scripted clock, a reading at the limit keeps `stopped_at_its_open` waiting and the next
    /// reading, one nanosecond past the limit, ends it with `TimedOut`.
    /// A writer that stops inside the reading that passes the limit is found stopped by the look
    /// behind that reading, and its file is installed.
    /// A writer stopped at its open installs the file even when another child's exit is pending,
    /// and that exit stays waitable.
    #[test]
    fn a_writer_that_ends_runs_on_or_stops_away_from_its_open_is_refused_with_no_step_beside_it() {
        match started_again(AWAY_AT) {
            Some(place) => away(&place),
            None => restarted(AWAY, AWAY_AT, "away", &[]),
        }
    }

    /// A `waitid` for any child fails with `ECHILD` in a process that has no child, running or
    /// unreaped. `WNOWAIT` leaves a child it finds waitable.
    fn childless() -> bool {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer
        // to a local that lives across the call.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            libc::waitid(libc::P_ALL, 0, &mut info, options)
        };
        waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
    }

    fn reaped(place: &Path) {
        let file = place.join("stand-in");
        let ignored = crate::fis_support::window::ignores(libc::SIGCHLD);
        if arm(place) == "ignored" {
            assert!(ignored, "the window starts with SIGCHLD ignored");
            let message = refusal(std::panic::catch_unwind(|| executable(&file, TEXT)));
            let reason = "SIGCHLD is ignored, so the kernel reaps the child";
            assert_eq!(
                message,
                format!("{} is not written: {reason}", file.display())
            );
            assert!(childless(), "the refused writer started no child");
            assert!(absent(&file), "no child wrote");
            return;
        }
        assert!(!ignored, "the window starts with SIGCHLD at its default");
        assert_eq!(
            std::env::var("SHELLOPTS").as_deref(),
            Ok("noexec"),
            "the window carries a shell option under which a shell runs no command"
        );
        executable(&file, TEXT);
        written(&file);
        assert_eq!(shown(start(&file)), Ok(Some(7)));
        std::env::set_current_dir(place).expect("the working directory changes");
        executable(Path::new("--help"), TEXT);
        written(&place.join("--help"));
    }

    const REAPED: &str =
        "restart::writer::cases::a_stand_in_is_not_written_where_the_kernel_reaps_the_writer";
    const REAPED_AT: &str = "KESTRIKE_TOOLS_WRITER_REAPED";

    /// An ignored SIGCHLD makes the kernel reap the writer's child, so `executable` refuses ahead
    /// of spawning. The default SIGCHLD disposition provides the control.
    #[test]
    fn a_stand_in_is_not_written_where_the_kernel_reaps_the_writer() {
        match started_again(REAPED_AT) {
            Some(place) => reaped(&place),
            None => {
                restarted(REAPED, REAPED_AT, "ignored", &["--ignore-signal=CHLD"]);
                let options = ["--default-signal=CHLD", "SHELLOPTS=noexec"];
                restarted(REAPED, REAPED_AT, "default", &options);
            }
        }
    }

    fn refused(place: &Path) {
        let below = place.join("missing/stand-in");
        let error = install(&below, TEXT.as_bytes(), 0o755, |_| {
            panic!("unexpected child")
        })
        .expect_err("the parent directory is missing");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(absent(&place.join("missing")));
        let file = place.join("stand-in");
        let error = install_with(&file, b"", 0o755, "a\0b", LIMIT, |_| {
            panic!("unexpected child")
        })
        .expect_err("the writer command contains NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(childless());
        assert!(absent(&file));
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        fs::write(&file, b"kept").unwrap();
        let parent = File::open(place).unwrap();
        parent
            .set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
            .unwrap();
        let saved = getrlimit(Resource::Fsize);
        setrlimit(
            Resource::Fsize,
            Rlimit {
                current: Some(4),
                ..saved
            },
        )
        .unwrap();
        let too_large = install(&file, b"long!", 0o755, |_| panic!("unexpected child"));
        assert_eq!(too_large.unwrap_err().raw_os_error(), Some(libc::EFBIG));
        assert_eq!(fs::read(&file).unwrap(), b"kept");
        assert_eq!(
            parent.metadata().unwrap().modified().unwrap(),
            std::time::UNIX_EPOCH
        );
        install(&file, b"fits", 0o755, |_| {}).unwrap();
        setrlimit(Resource::Fsize, saved).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"fits");
        assert_eq!(fs::read_dir(place).unwrap().count(), 1);
    }

    const REFUSED: &str =
        "restart::writer::cases::a_write_that_fails_and_a_writer_that_cannot_start_are_named";
    const REFUSED_AT: &str = "KESTRIKE_TOOLS_WRITER_REFUSED";

    #[test]
    fn a_write_that_fails_and_a_writer_that_cannot_start_are_named() {
        match started_again(REFUSED_AT) {
            Some(place) => refused(&place),
            None => restarted(REFUSED, REFUSED_AT, "refused", &["--default-signal=XFSZ"]),
        }
    }

    fn fifo(place: &Path) -> std::path::PathBuf {
        let fifo = place.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        // The process's umask filters the mode `mkfifo` is given, so the owner's read and write
        // bits are set on the entry itself.
        fs::set_permissions(&fifo, fs::Permissions::from_mode(0o600))
            .expect("the FIFO's mode is set");
        fifo
    }

    /// The script exits with status 97 if the procfs read fails or 98 if the environment is
    /// nonempty. Otherwise, the script stops itself.
    const STOPS_WHEN_EMPTY: &str =
        "env=$(/bin/cat /proc/$$/environ) || exit 97; [ -z \"$env\" ] || exit 98; kill -STOP $$";

    fn limited(place: &Path) {
        super::super::own_proc();
        let file = place.join("stand-in");
        fs::write(&file, b"kept").unwrap();
        assert!(std::env::var_os(LIMITED_AT).is_some());
        let limit = Duration::from_millis(300);
        let error = install_with(
            &file,
            TEXT.as_bytes(),
            0o755,
            STOPS_WHEN_EMPTY,
            limit,
            |_| Ok(()),
        )
        .expect_err("the stopped writer needs to be killed");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(
            error.to_string().contains("unix_wait_status(9, "),
            "{error}"
        );
        assert!(childless(), "the killed writer is reaped");
        assert_eq!(fs::read(&file).unwrap(), b"kept");
        assert_eq!(fs::read_dir(place).unwrap().count(), 1);
    }

    const LIMITED: &str =
        "restart::writer::cases::a_writer_past_its_limit_is_killed_reaped_and_named";
    const LIMITED_AT: &str = "KESTRIKE_TOOLS_WRITER_LIMITED";

    #[test]
    fn a_writer_past_its_limit_is_killed_reaped_and_named() {
        match started_again(LIMITED_AT) {
            Some(place) => limited(&place),
            None => restarted(LIMITED, LIMITED_AT, "limited", &[]),
        }
    }

    const DIAGNOSTIC: &str = "restart::writer::cases::a_failed_writer_reports_bounded_stderr_while_an_inheriting_fork_lives";
    const DIAGNOSTIC_AT: &str = "KESTRIKE_TOOLS_WRITER_DIAGNOSTIC";

    #[test]
    fn a_failed_writer_reports_bounded_stderr_while_an_inheriting_fork_lives() {
        let Some(place) = started_again(DIAGNOSTIC_AT) else {
            return restarted(DIAGNOSTIC, DIAGNOSTIC_AT, "diagnostic", &[]);
        };
        let leaf = place.join("stand-in");
        let rows = [
            (
                "printf 'writer message:' >&2; exit 7",
                "writer message:".to_owned(),
            ),
            (
                "{ printf 'writer message:'; printf '%16384s' .; printf 'over the limit'; } >&2; exit 7",
                format!(
                    "writer message:{}",
                    " ".repeat(16 * 1024 - "writer message:".len())
                ),
            ),
        ];
        for (script, expected) in rows {
            let mut holder = None;
            let error = install_with(&leaf, b"", 0o755, script, LIMIT, |_| {
                holder = Some(Holder::forked());
                Ok(())
            })
            .expect_err("the writer exits with status 7");
            holder.expect("the inheriting fork ran").released();
            assert!(childless());
            assert_eq!(error.kind(), io::ErrorKind::Other);
            let text = error.to_string();
            let diagnostic = text
                .strip_prefix("writer ended with exit status: 7: ")
                .expect("the exit status is reported");
            assert_eq!(diagnostic, expected);
            assert_eq!(fs::read_dir(&place).unwrap().count(), 0);
        }
    }

    fn held(place: &Path) {
        let fifo = fifo(place);
        let script = format!("exec 3< {}", super::super::shell_word(&fifo));
        install_with(
            &place.join("stand-in"),
            TEXT.as_bytes(),
            0o755,
            &script,
            LIMIT,
            |_| {
                File::create_new(place.join("started")).expect("the marker is made");
                Ok(())
            },
        )
        .expect("the writer returns");
    }

    fn runs(needle: &[u8]) -> bool {
        let entries = fs::read_dir("/proc").expect("procfs is mounted");
        entries.filter_map(Result::ok).any(|entry| {
            fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                let mut windows = cmdline.windows(needle.len());
                windows.any(|window| window == needle)
            })
        })
    }

    const HELD: &str =
        "restart::writer::cases::a_writer_held_at_its_open_ends_with_its_caller_s_process_group";
    const HELD_AT: &str = "KESTRIKE_TOOLS_WRITER_HELD";

    /// The caller's process group includes its writer, which a FIFO blocks. The writer's command
    /// line holds the FIFO's path, which shows the writer running before the kill of that group
    /// and gone after it.
    #[test]
    fn a_writer_held_at_its_open_ends_with_its_caller_s_process_group() {
        if let Some(place) = started_again(HELD_AT) {
            return held(&place);
        }
        waitable().expect("the caller can be waited for");
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(["--exact", HELD, "--nocapture", "--test-threads", "1"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let start = Start::named(&mut command, HELD_AT, "held");
        let marker = start.place().join("started");
        let fifo = start.place().join("fifo");
        let script = format!("exec 3< {}", super::super::shell_word(&fifo));
        let needle = [script.as_bytes(), b"\0"].concat();
        let mut caller = command.spawn().expect("the test executable starts");
        let begun = Instant::now();
        while !marker.exists() {
            let ended = caller.try_wait().expect("the caller is waited for");
            assert_eq!(ended, None, "the caller ended ahead of its writer's start");
            if begun.elapsed() > RESTART {
                let ended = (caller.kill(), caller.wait());
                panic!("the caller started no writer within {RESTART:?}: {ended:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let stood = runs(&needle);
        let group = -libc::pid_t::try_from(caller.id()).expect("a process id fits");
        // SAFETY: A negated leader PID directs `kill` to the process group. The group's leader
        // remains unreaped, since this thread is its one waiter and has reaped no child, so the
        // group is the caller's.
        let killed = unsafe { libc::kill(group, libc::SIGKILL) };
        let reaped = caller.wait().expect("the caller is reaped");
        assert!(
            stood,
            "the writer runs before the kill of its caller's group"
        );
        assert_eq!((killed, reaped.signal()), (0, Some(libc::SIGKILL)));
        let begun = Instant::now();
        while runs(&needle) {
            let waited = begun.elapsed();
            assert!(waited < Duration::from_secs(30), "the writer still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    const CLOSED: &str =
        "restart::writer::cases::a_process_with_two_standard_descriptors_closed_writes_a_stand_in";
    const CLOSED_AT: &str = "KESTRIKE_TOOLS_WRITER_CLOSED";

    /// An install holds in a process whose standard input and standard error are closed. The
    /// staging directory's first descriptor is then 2, the number the writer's start gives to
    /// the writer's standard error ahead of its change of directory. The case rejects a stage
    /// that names its directory to the writer by such a number. The restarted process puts its
    /// standard error back ahead of its assertions.
    #[test]
    fn a_process_with_two_standard_descriptors_closed_writes_a_stand_in() {
        let Some(place) = started_again(CLOSED_AT) else {
            return restarted(CLOSED, CLOSED_AT, "closed", &[]);
        };
        let file = place.join("stand-in");
        let error = io::stderr().as_fd().try_clone_to_owned();
        let error = error.expect("standard error is copied");
        // SAFETY: the restarted process runs this one case, and no other thread of it opens a
        // descriptor while 0 and 2 are closed.
        unsafe {
            libc::close(libc::STDIN_FILENO);
            libc::close(libc::STDERR_FILENO);
        }
        let installed = install(&file, TEXT.as_bytes(), 0o755, |_| {});
        // SAFETY: `error` is open, and 2 is this process's to give.
        let restored = unsafe { libc::dup2(error.as_raw_fd(), libc::STDERR_FILENO) };
        assert_eq!(restored, libc::STDERR_FILENO, "standard error is put back");
        installed.expect("the writer installs the file");
        written(&file);
        assert_eq!(fs::read_dir(&place).unwrap().count(), 1);
    }

    /// An install adds to the executable's count of forks what a start with a working directory
    /// and no hook adds, where a start behind an empty hook adds one.
    #[cfg(target_env = "gnu")]
    #[test]
    fn an_install_forks_as_a_start_with_no_hook_does() {
        const CASE: &str = "restart::writer::cases::an_install_forks_as_a_start_with_no_hook_does";
        const AT: &str = "KESTRIKE_TOOLS_WRITER_UNFORKED";
        let Some(place) = started_again(AT) else {
            return restarted(CASE, AT, "unforked", &[]);
        };
        let forks = |start: &mut dyn FnMut()| {
            let before = crate::FORKS.load(std::sync::atomic::Ordering::Relaxed);
            start();
            crate::FORKS.load(std::sync::atomic::Ordering::Relaxed) - before
        };
        let (mut plain, mut hooked) = (Command::new("/bin/true"), Command::new("/bin/true"));
        plain.current_dir(&place);
        // SAFETY: the hook runs nothing in the child.
        unsafe { hooked.pre_exec(|| Ok(())) };
        let unhooked = forks(&mut || assert!(plain.status().unwrap().success()));
        let behind = forks(&mut || assert!(hooked.status().unwrap().success()));
        let installed = forks(&mut || executable(&place.join("stand-in"), TEXT));
        assert_eq!((behind, installed), (1, unhooked));
        written(&place.join("stand-in"));
    }
}
