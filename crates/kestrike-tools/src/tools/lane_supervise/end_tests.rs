use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use super::Line;

#[test]
fn each_line_reads_back_as_the_end_it_states() {
    assert_eq!(Line::Exit(7).text(), "exit 7\n");
    assert_eq!(Line::Signal(9).text(), "signal 9\n");
    for number in 0..=u8::MAX {
        for line in [Line::Exit(number), Line::Signal(number)] {
            assert_eq!(Line::read(line.text().as_bytes()), Some(line), "{line}");
        }
    }
}

#[test]
fn bytes_of_another_form_state_no_end() {
    let rows: [&[u8]; 28] = [
        b"",
        b"\n",
        b"\0",
        b"exit\n",
        b"exit \n",
        b"exit 7",
        b"signal 9",
        b"signal 9\n\n",
        b"signal 9\n\0",
        b"signal 9\nexit 0\n",
        b"signal 9\nsignal 9\n",
        b"signal 9\r\n",
        b"signal 9 \n",
        b" signal 9\n",
        b"signal  9\n",
        b"signal\t9\n",
        b"signal9\n",
        b"Signal 9\n",
        b"killed 9\n",
        b"exit 256\n",
        b"exit 1000\n",
        b"signal 999\n",
        b"exit 007\n",
        b"exit +7\n",
        b"exit -1\n",
        b"exit 0x7\n",
        b"exit \xff\n",
        "exit \u{663}\n".as_bytes(),
    ];
    for bytes in rows {
        assert_eq!(Line::read(bytes), None, "{bytes:?}");
    }
}

#[test]
fn a_wait_status_gives_its_exit_code_or_its_signal_and_a_stop_gives_none() {
    let rows = [
        (0, Some(Line::Exit(0))),
        (7 << 8, Some(Line::Exit(7))),
        (255 << 8, Some(Line::Exit(255))),
        (libc::SIGKILL, Some(Line::Signal(9))),
        (libc::SIGSEGV | 0x80, Some(Line::Signal(11))),
        (0x7f | (libc::SIGSTOP << 8), None),
        (0xffff, None),
    ];
    for (raw, line) in rows {
        assert_eq!(Line::of(ExitStatus::from_raw(raw)), line, "{raw:#x}");
    }
}
