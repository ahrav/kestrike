use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::{arm_part, decoded, part_by};
use crate::paths::tests::Scratch;
use crate::red_green::evidence::tests::mkfifo;
use crate::tools::json_field::document::Stop;

fn printed(file: &Path) -> Result<String, Stop> {
    arm_part(file.as_os_str())
}

#[track_caller]
fn refusal(file: &Path) -> String {
    let stop = printed(file).expect_err("the register is refused");
    assert_eq!(
        (stop.code, stop.named, stop.stdout.as_str()),
        (1, true, ""),
        "{}",
        stop.stderr
    );
    stop.stderr
}

#[test]
fn a_register_text_decodes_to_bits_31_to_24_and_bits_15_to_4() {
    for (text, pair) in [
        (&b"0x00000000410fd841\n"[..], (0x41, 0xd84)),
        (b"0x00000000411fd842\n", (0x41, 0xd84)),
        (b"0x00000000410fd4f1\n", (0x41, 0xd4f)),
        (b"0x00000000411fd401\n", (0x41, 0xd40)),
        (b"0x00000000410fd851\n", (0x41, 0xd85)),
        (b"0x00000000480fd841\n", (0x48, 0xd84)),
        (b"0x410FD841", (0x41, 0xd84)),
        (b"0xABCDEF89\n", (0xab, 0xef8)),
        (b"0x0", (0, 0)),
        (b"0x5a5a5a5a410fd841\n", (0x41, 0xd84)),
        (b"0xffffffffffffffff\n", (0xff, 0xfff)),
    ] {
        assert_eq!(decoded(text), Some(pair), "{}", text.escape_ascii());
    }
}

#[test]
fn a_text_other_than_0x_and_1_to_16_hexadecimal_digits_and_one_line_feed_decodes_to_nothing() {
    for text in [
        &b"410fd841\n"[..],
        b"",
        b"\n",
        b"0x",
        b"0x\n",
        b"0X410fd841\n",
        b"0x00000000410fd841\n0x00000000410fd841\n",
        b"0x00000000410fd841\n\n",
        b"0x100000000410fd841\n",
        b"0x00000000000000041\n",
        b"0x00000000410fd841 x\n",
        b" 0x410fd841\n",
        b"0x410fd841\r\n",
        b"0x0000000041\x000fd841\n",
        b"0x410fd84g\n",
        b"0x+410fd841\n",
        b"0x-1\n",
        b"0x410f_d841\n",
        "0x41\u{e9}fd841\n".as_bytes(),
        "0x41\u{ff11}fd841\n".as_bytes(),
        "0x41\u{ff21}fd841\n".as_bytes(),
        b"0x41\xfffd841\n",
    ] {
        assert_eq!(decoded(text), None, "{}", text.escape_ascii());
    }
}

#[test]
fn arm_part_prints_the_pair_of_a_register_file_and_nothing_where_the_path_names_no_entry() {
    let scratch = Scratch::new("arm-part");
    let root = &scratch.0;
    let register = root.join("midr_el1");
    symlink("midr_el1", root.join("link")).unwrap();
    for (text, line) in [
        ("0x00000000410fd841\n", "0x41 0xd84\n"),
        ("0x00000000410fd4f1\n", "0x41 0xd4f\n"),
        ("0x00000000480fd841", "0x48 0xd84\n"),
        ("0x1\n", "0x00 0x000\n"),
    ] {
        fs::write(&register, text).unwrap();
        assert_eq!(printed(&register), Ok(line.to_owned()), "{text:?}");
        assert_eq!(printed(&root.join("link")), Ok(line.to_owned()), "{text:?}");
    }
    for absent in ["absent", "absent/under", "midr_el1/under"] {
        assert_eq!(printed(&root.join(absent)), Ok(String::new()), "{absent}");
    }
}

#[test]
fn arm_part_refuses_an_entry_that_gives_no_register_text() {
    let scratch = Scratch::new("arm-part-refused");
    let root = &scratch.0;
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    symlink("link-to-itself", root.join("link-to-itself")).unwrap();
    fs::create_dir(root.join("directory")).unwrap();
    mkfifo(&root.join("fifo"));
    for name in ["link-to-nothing", "link-to-itself", "link-to-itself/under"] {
        let file = root.join(name);
        let reason = refusal(&file);
        let head = format!("reading {} failed: ", file.display());
        assert!(reason.starts_with(&head), "{name}: {reason}");
    }
    for name in ["directory", "fifo"] {
        let file = root.join(name);
        let expected = format!(
            "reading {} failed: the entry is no regular file",
            file.display()
        );
        assert_eq!(refusal(&file), expected, "{name}");
    }
    let register = root.join("midr_el1");
    for (text, shown) in [
        ("0x410fd84g\n", r"0x410fd84g\n"),
        ("", ""),
        ("0x41\0\n", r"0x41\x00\n"),
        ("0x00000000410fd841\n\n", r"0x00000000410fd841\n\n"),
        ("0x100000000410fd8412345", "0x100000000410fd8412"),
    ] {
        fs::write(&register, text).unwrap();
        let expected = format!(
            "{} reads `{shown}`, not `0x` followed by 1 to 16 hexadecimal digits",
            register.display()
        );
        assert_eq!(refusal(&register), expected, "{text:?}");
    }
}

#[test]
fn arm_part_refuses_a_register_file_the_user_cannot_open() {
    let scratch = Scratch::new("arm-part-closed");
    let register = scratch.0.join("midr_el1");
    fs::write(&register, "0x00000000410fd841\n").unwrap();
    fs::set_permissions(&register, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&register).is_ok() {
        eprintln!(
            "arm_part_refuses_a_register_file_the_user_cannot_open: this process opens a mode \
             000 file, as root does, so the mode binds nothing and the row is skipped"
        );
        return;
    }
    let reason = refusal(&register);
    let head = format!("reading {} failed: ", register.display());
    assert!(reason.starts_with(&head), "{reason}");
}

/// `Failing` yields its bytes and then fails each read with `EIO`.
struct Failing(&'static [u8]);

impl Read for Failing {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.0.is_empty() {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        let taken = self.0.len().min(buffer.len());
        buffer[..taken].copy_from_slice(&self.0[..taken]);
        self.0 = &self.0[taken..];
        Ok(taken)
    }
}

/// At EOF, `part_by` decodes the complete register text into `(implementer, part)`. Even after
/// reading the complete register text, `part_by` reports `EIO` if the next read fails with `EIO`.
#[test]
fn arm_part_refuses_a_register_whose_read_fails_at_its_start_or_behind_a_whole_register_text() {
    let file = OsStr::new("/a/register");
    let whole = b"0x00000000410fd841\n";
    assert_eq!(
        part_by(file, |_| Ok(&whole[..])),
        Ok("0x41 0xd84\n".to_owned())
    );
    for given in [&b""[..], b"0x", b"0x00000000410fd841", whole] {
        let shown = given.escape_ascii();
        let stop = part_by(file, |_| Ok(Failing(given))).expect_err("the failed read is refused");
        assert_eq!(
            (stop.code, stop.named, stop.stdout.as_str()),
            (1, true, ""),
            "{shown}: {}",
            stop.stderr
        );
        assert_eq!(
            stop.stderr, "reading /a/register failed: Input/output error (os error 5)",
            "{shown}"
        );
    }
}
