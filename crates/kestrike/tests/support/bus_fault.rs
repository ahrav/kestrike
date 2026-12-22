//! A host program that takes a bus fault outside every mapped BAR ends by SIGBUS.
//!
//! A preloaded shim reads a mapped page behind its file's end from a destructor, so the fault
//! arrives during program exit. `timeout` bounds the run, and `env` sets the shim's variables
//! for the program alone.

use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Output};

const SHIM: &str = r#"#define _GNU_SOURCE
#include <fcntl.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <unistd.h>

__attribute__((destructor)) static void fault_at_exit(void)
{
	const char *path = getenv("KESTRIKE_BUS_FAULT_FILE");
	volatile char *page;
	int fd;

	if (path == NULL) {
		return;
	}
	fd = open(path, O_RDONLY);
	page = mmap(NULL, 4096, PROT_READ, MAP_SHARED, fd, 0);
	if (fd < 0 || page == MAP_FAILED || prctl(PR_SET_DUMPABLE, 0) != 0) {
		_exit(97);
	}
	_exit(98 + (page[0] & 0));
}
"#;

const SIGBUS: i32 = 7;
const BOUND_SECONDS: &str = "10";
/// `timeout` exits with this status where it ended the program at the bound with SIGKILL.
const AT_THE_BOUND: i32 = 137;

fn started(shim: &Path, mapped: Option<&Path>, program: &str) -> Output {
    let mut preload = OsString::from("LD_PRELOAD=");
    preload.push(shim);
    let mut command = Command::new("timeout");
    command
        .env_clear()
        .args(["--signal=KILL", BOUND_SECONDS, "env"])
        .arg(preload);
    if let Some(mapped) = mapped {
        let mut file = OsString::from("KESTRIKE_BUS_FAULT_FILE=");
        file.push(mapped);
        command.arg(file);
    }
    command.arg(program).output().unwrap()
}

/// With `LD_PRELOAD` as its only environment variable and no arguments, `program` must exit
/// with usage status 2. When `KESTRIKE_BUS_FAULT_FILE` names the empty file, `program` must
/// terminate by SIGBUS. The caller supplies an existing directory in `dir`.
pub fn a_bus_fault_at_exit_ends_the_program_by_sigbus(dir: &Path, program: &str) {
    let (source, shim, mapped) = (
        dir.join("fault.c"),
        dir.join("fault.so"),
        dir.join("mapped"),
    );
    fs::write(&source, SHIM).unwrap();
    File::create_new(&mapped).unwrap();
    let compiled = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .args([&shim, &source])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "compiling the shim: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let plain = started(&shim, None, program);
    assert_eq!(
        plain.status.code(),
        Some(2),
        "{program} under the shim alone: {}",
        String::from_utf8_lossy(&plain.stderr)
    );
    let faulted = started(&shim, Some(&mapped), program);
    let status = faulted.status;
    assert_ne!(
        status.code(),
        Some(AT_THE_BOUND),
        "{program} still ran at {BOUND_SECONDS} seconds, so a SIGBUS handler returned to the \
         faulting read"
    );
    assert!(
        status.signal() == Some(SIGBUS) || status.code() == Some(128 + SIGBUS),
        "{program} ended {status:?}: {}",
        String::from_utf8_lossy(&faulted.stderr)
    );
}
