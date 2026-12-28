//! The words `batch` passes to `ip -batch`.

use super::*;

/// The words `ip -batch` takes from one line of its input. `ip` holds the
/// line as a C string, so the line ends at its first NUL; it cuts the line
/// at the first `#`, and splits the rest at spaces, tabs, carriage returns
/// and line feeds. Quoted words are left out: `batch` refuses every word
/// that opens with a quote.
fn ip_words(line: &str) -> Vec<&str> {
    let line = line.split('\0').next().unwrap_or_default();
    let line = line.split('#').next().unwrap_or_default();
    line.split([' ', '\t', '\r', '\n'])
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether `batch` either refuses `command` or gives `ip -batch` one line
/// whose words are `command`'s.
fn passes_or_refuses(command: &[&str]) -> bool {
    match batch([command.iter().copied()]) {
        None => true,
        Some(input) => {
            let lines: Vec<&str> = input.split_terminator('\n').collect();
            lines.len() == 1 && ip_words(lines[0]) == command
        }
    }
}

/// `batch` either refuses a command or gives `ip -batch` a line that `ip`
/// reads as the command's own words. A word holding a NUL ends the line
/// `ip` reads, so `ip` drops the rest of the word and every later word of
/// the command, the `dev` word included.
#[test]
fn batch_refuses_a_word_holding_nul_or_passes_it_as_itself() {
    let ordinary = [
        "route",
        "replace",
        "10.1.0.0/16",
        "via",
        "10.0.1.1",
        "dev",
        "if5",
    ];
    assert!(
        passes_or_refuses(&ordinary),
        "control: an ordinary command is passed as itself"
    );
    assert!(
        batch([ordinary.iter().copied()]).is_some(),
        "control: an ordinary command is not refused"
    );
    let comment = ["route", "replace", "10.1.0.0/16#", "dev", "if5"];
    assert!(
        passes_or_refuses(&comment),
        "control: a comment word is refused"
    );
    let nul = [
        "route",
        "replace",
        "10.1.0.0/16",
        "via",
        "10.0.1.1\0",
        "dev",
        "if5",
    ];
    assert!(
        passes_or_refuses(&nul),
        "batch gave ip the line {:?}, which ip reads as {:?}",
        batch([nul.iter().copied()]),
        batch([nul.iter().copied()]).as_deref().map(ip_words)
    );
}

/// Whether `batch` refuses the route command whose gateway word is `word`.
fn refuses(word: &str) -> bool {
    batch([["route", "replace", "10.1.0.0/16", "via", word, "dev", "if5"]]).is_none()
}

/// `batch` refuses a word holding a backslash wherever it stands in the
/// word, and passes the same command without it. `ip` joins a line that
/// ends in a backslash to the next; `batch` ends every word with a space,
/// so no word's backslash ends a line, and the refusal is wider than the
/// join.
#[test]
fn batch_refuses_a_word_holding_a_backslash() {
    assert!(!refuses("10.0.1.1"), "control: an ordinary word is passed");
    for word in ["10.0.1.1\\", "10.0\\.1.1", "\\10.0.1.1"] {
        assert!(refuses(word), "{word:?}");
    }
}

/// `batch` refuses a word holding whitespace: `ip` would read a space, a tab
/// or a carriage return inside a word as the end of the word, and a line
/// feed as the end of the command.
#[test]
fn batch_refuses_a_word_holding_whitespace() {
    assert!(!refuses("10.0.1.1"), "control: an ordinary word is passed");
    for word in ["10.0.1.1 x", "10.0.1.1\tx", "10.0.1.1\rx", "10.0.1.1\nx"] {
        assert!(refuses(word), "{word:?}");
    }
}

#[test]
fn a_control_file_write_refuses_a_symbolic_link_at_the_file_s_name_and_leaves_its_target() {
    use super::super::fixture::{BDF, Fixture};
    let fixture = Fixture::new(4096);
    let function = fixture.host.pci(BDF);
    let (file, aside) = (function.join("driver_override"), function.join("aside"));
    let plain = SysfsKernel.write(&file, "nvme");
    assert_eq!(plain.map_err(|error| error.raw_os_error()), Ok(()));
    assert_eq!(fs::read_to_string(&file).unwrap(), "nvme", "a regular file");
    fs::rename(&file, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &file).unwrap();
    let linked = SysfsKernel.write(&file, "vfio-pci");
    assert_eq!(
        linked.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ELOOP)),
        "a symbolic link at the file's name"
    );
    assert_eq!(fs::read_to_string(&aside).unwrap(), "nvme", "the target");
}
