use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{MANAGER, SHOW, asking, replied};
use crate::fixture::Scratch;
use crate::state::tests::spawned;

/// Names, for the case [`child`], the script it starts in the service manager's place.
const SCRIPT: &str = "KESTRIKE_RECONCILER_MANAGER_SCRIPT";

/// Prints the byte count of the environment its process was started with, and the file that process has as
/// its standard input.
const WITNESS: &str =
    "#!/bin/sh\n/usr/bin/wc -c < /proc/$$/environ\n/usr/bin/readlink /proc/$$/fd/0\n";

/// A script of `text` in `scratch` that the kernel starts. The text is written to a file beside it and
/// `/bin/cp` makes the script, so this process never held the script open for writing: a child that another
/// case forks holds a copy of each descriptor of this process until its exec, and the kernel starts no file
/// that is open for writing.
fn script(scratch: &Scratch, name: &str, text: &str) -> PathBuf {
    let source = scratch.write(&format!("{name}.text"), text);
    let script = scratch.path().join(name);
    let copied = spawned(Command::new("/bin/cp").arg(&source).arg(&script)).unwrap();
    assert!(copied.status.success(), "{copied:?}");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    script
}

/// The command that asks the service manager names its program by the absolute path `/usr/bin/systemctl`, so
/// no `PATH` is searched for it, and gives it the words that print the unit's four properties in one reply.
#[test]
fn the_manager_s_command_is_systemctl_by_its_absolute_path_with_the_unit_s_four_properties() {
    let command = asking(MANAGER, &SHOW);
    assert_eq!(command.get_program(), "/usr/bin/systemctl");
    let words: Vec<&OsStr> = command.get_args().collect();
    let show = [
        "show",
        "-p",
        "ActiveState",
        "-p",
        "MainPID",
        "-p",
        "InvocationID",
        "-p",
        "ExecStart",
        "kestrike-reconciler",
    ];
    assert_eq!(words, show);
}

/// The child of the case below. Under [`SCRIPT`] it runs the manager's command, built for that script in the
/// program's place, and prints the reply. With no [`SCRIPT`] it does nothing.
#[test]
fn child() {
    let Ok(script) = std::env::var(SCRIPT) else {
        return;
    };
    let ended = spawned(&mut asking(&script, &SHOW));
    println!("\nreply: {:?}", replied(&script, ended));
}

/// The program the word starts gets an empty environment and no standard input: a script in its place reads 0
/// bytes of environment and `/dev/null` as its standard input. The command runs in a child of this test binary
/// whose environment holds [`SCRIPT`] and whose standard input is a pipe, so a command that handed either on
/// would give the script that variable or that pipe, whatever the streams of the suite's own run.
#[test]
fn the_manager_s_program_gets_an_empty_environment_and_no_standard_input() {
    let scratch = Scratch::new("manager-witness");
    let script = script(&scratch, "witness", WITNESS);
    let mut child = Command::new(std::env::current_exe().unwrap());
    let case = "running_file::tests::child";
    child
        .args([case, "--exact", "--nocapture", "--test-threads", "1"])
        .env(SCRIPT, &script)
        .stdin(Stdio::piped());
    let output = spawned(&mut child).unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && printed.contains("\nreply: Ok(\"0\\n/dev/null\\n\")\n"),
        "{}\n{printed}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A program that does not start, one that ends with a status other than 0 and one whose reply is outside
/// UTF-8 each give a cause that names the program, and no reply: an absent path, whose cause is the system's
/// error behind the program's name, a script that exits 3 behind a line it printed, and a script that prints
/// the byte 0xff.
#[test]
fn a_manager_that_does_not_start_that_fails_or_that_prints_no_utf_8_gives_its_cause_and_no_reply() {
    let scratch = Scratch::new("manager-causes");
    let failing = script(
        &scratch,
        "failing",
        "#!/bin/sh\necho ActiveState=active\nexit 3\n",
    );
    let garbled = script(&scratch, "garbled", "#!/bin/sh\nprintf '\\377\\n'\n");
    let absent = scratch.path().join("absent");
    let asked = |program: &Path| {
        let program = program.to_str().unwrap();
        replied(program, spawned(&mut asking(program, &SHOW)))
    };
    let cause = |program: &Path, cause: &str| Err(format!("{}{cause}", program.display()));
    assert_eq!(
        asked(&absent),
        cause(&absent, ": No such file or directory (os error 2)")
    );
    assert_eq!(
        asked(&failing),
        cause(&failing, " ended with exit status: 3")
    );
    assert_eq!(
        asked(&garbled),
        cause(&garbled, " printed a reply outside UTF-8")
    );
}

/// STARTS-NOTHING-IT-NAMES: the service manager's program is the one program the module starts. No case runs
/// `manager`, which would start that program on the host, so this one reads the module's text with its
/// comment lines left out. The code names one `Command::new`, in `asking`. The body of `manager` is its one
/// statement, which hands [`MANAGER`] to `asking` and to `replied` and takes nothing else. And `asking(`
/// stands twice, at its definition and in that statement. A `manager` that named `systemctl` for a search of
/// `PATH` would hold another body, and a second command that started a file the word names, the running file
/// among them, would name a second `Command::new` or call `asking` once more.
#[test]
fn the_module_s_text_names_one_command_and_manager_starts_it_for_the_constant_alone() {
    let source = include_str!("running_file.rs");
    let code: Vec<&str> = (source.lines())
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    let code = code.join("\n");
    assert_eq!(code.matches("Command::new").count(), 1);
    assert_eq!(code.matches("asking(").count(), 2);
    let opening = "pub fn manager() -> Result<String, String> {\n";
    let (_, rest) = code
        .split_once(opening)
        .expect("the module defines manager");
    let (body, _) = rest.split_once("\n}\n").expect("manager's body ends");
    // The statement is compared in two parts: a case of `state::tests` counts, by their text, the calls by
    // which a test source of this crate starts a command, and this file starts none by that name.
    let call = body.strip_prefix("    replied(MANAGER, asking(MANAGER, &SHOW).");
    assert_eq!(call, Some("output())"), "{body}");
}
