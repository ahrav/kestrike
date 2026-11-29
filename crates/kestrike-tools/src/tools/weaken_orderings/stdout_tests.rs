use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::Patient;
use crate::process::Interrupt;

fn nonblocking(fd: &impl AsRawFd, on: bool) {
    // SAFETY: The test holds `fd` open across both calls. `F_GETFL` needs no variadic argument;
    // `F_SETFL` takes an integer flag mask.
    let set = unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        let flags = if on {
            flags | libc::O_NONBLOCK
        } else {
            flags & !libc::O_NONBLOCK
        };
        libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags)
    };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
}

fn full_pipe() -> (std::io::PipeReader, std::io::PipeWriter, usize) {
    let (reader, mut writer) = std::io::pipe().expect("a pipe");
    nonblocking(&writer, true);
    let mut filled = 0;
    for chunk in [&[b'.'; 4096][..], &[b'.'; 1][..]] {
        loop {
            match writer.write(chunk) {
                Ok(written) => filled += written,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => panic!("{error}"),
            }
        }
    }
    nonblocking(&writer, false);
    (reader, writer, filled)
}

fn drained(reader: &mut std::io::PipeReader) -> Vec<u8> {
    nonblocking(reader, true);
    let mut bytes = Vec::new();
    let mut buffer = [0; 65536];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => bytes.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
            Err(error) => panic!("{error}"),
        }
    }
    nonblocking(reader, false);
    bytes
}

#[test]
fn a_recorded_signal_ends_a_write_that_a_full_pipe_stalls() {
    let (mut reader, writer, filled) = full_pipe();
    let interrupt = Interrupt::new();
    let returned = AtomicBool::new(false);
    let (ended, held) = std::thread::scope(|scope| {
        let helper = scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            interrupt.record(libc::SIGTERM);
            let recorded = Instant::now();
            while !returned.load(Ordering::SeqCst) && recorded.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(10));
            }
            drained(&mut reader)
        });
        let mut out = Patient {
            fd: writer.as_fd(),
            interrupt: &interrupt,
        };
        let ended = out.write(b"line\n");
        returned.store(true, Ordering::SeqCst);
        (ended, helper.join().expect("the helper ends"))
    });
    let error = ended.expect_err("the signal ends the write");
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
    assert_eq!(held, vec![b'.'; filled], "the pipe holds its filler alone");
}

#[test]
fn a_pipe_with_room_takes_the_whole_line_and_a_closed_one_refuses_it() {
    let (mut reader, writer) = std::io::pipe().expect("a pipe");
    let interrupt = Interrupt::new();
    let line: Vec<u8> = (0..200_000u32).map(|at| b'a' + (at % 26) as u8).collect();
    let read = std::thread::scope(|scope| {
        let draining = scope.spawn(|| {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).expect("reads");
            bytes
        });
        {
            let mut out = Patient {
                fd: writer.as_fd(),
                interrupt: &interrupt,
            };
            out.write_all(&line)
                .and_then(|()| out.flush())
                .expect("written");
        }
        drop(writer);
        draining.join().expect("the reader ends")
    });
    assert_eq!(read, line);
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    let mut out = Patient {
        fd: writer.as_fd(),
        interrupt: &interrupt,
    };
    let error = out.write_all(b"line\n").expect_err("no reader stands");
    assert_eq!(error.kind(), ErrorKind::BrokenPipe, "{error}");
}
