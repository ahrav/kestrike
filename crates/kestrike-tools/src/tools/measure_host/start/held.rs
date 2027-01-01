use std::fs;
use std::io;
use std::path::Path;

fn gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

pub(super) fn holder(proc: &Path, queue: &Path, device: &str) -> io::Result<Option<String>> {
    if queue.try_exists()? {
        return Ok(Some("udev's queue of events".to_owned()));
    }
    let own = |target: &Path| {
        let rest = target
            .to_str()
            .and_then(|target| target.strip_prefix(device));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('p'))
    };
    for process in fs::read_dir(proc)? {
        let process = process?;
        let name = process.file_name();
        let name = name.to_string_lossy();
        if !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let table = match fs::read_dir(process.path().join("fd")) {
            Err(error) if gone(&error) => continue,
            table => table?,
        };
        for file in table {
            match file.and_then(|file| fs::read_link(file.path())) {
                Ok(target) if own(&target) => return Ok(Some(format!("process {name}"))),
                Err(error) if !gone(&error) => return Err(error),
                _ => {}
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
