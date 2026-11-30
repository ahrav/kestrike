use std::fs;
use std::io;
use std::path::PathBuf;

use super::{MAPPINGS_BYTES, fill, read_closing, record};
use crate::fixtures::close;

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

/// `read_closing` checks the open descriptor's metadata before and after reading the bytes.
/// `read_closing` returns `EBUSY` if the file size or modification time differs between the two
/// checks.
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
    let read = read_closing(&path, fs::File::metadata, close).expect("an unchanged file reads");
    assert_eq!(read, EBS);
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
