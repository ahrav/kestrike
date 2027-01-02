//! The command over an output file that gives no copy of its descriptor.

use std::fs::{self, File};
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{LINKING, answered};
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;
use crate::restart::{rerun, started_again};

/// The copier of this case: it copies every output file's descriptor but that of Quint's.
fn copied(file: &File) -> io::Result<File> {
    let name = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    match name.ends_with("quint.txt") {
        true => Err(io::Error::from_raw_os_error(libc::EMFILE)),
        false => file.try_clone(),
    }
}

/// The command runs whole, from its words to its exit, with [`copied`] in the place of `File::try_clone`. The
/// refusal names Quint's output file, the exit is 1, and Quint, which would leave the file `entered`, was not
/// started. The case runs the command in a process of its own, whose `PATH` and `QUINT_HOME` name the stand-ins.
#[test]
fn a_quint_with_no_copy_of_its_output_file_is_no_start_and_the_line_names_the_file() {
    const NAME: &str =
        "a_quint_with_no_copy_of_its_output_file_is_no_start_and_the_line_names_the_file";
    const START: &str = "KESTRIKE_TOOLS_QUINT_COMPILED_COPY";
    if started_again(START).is_none() {
        let scratch = Scratch::new("quint-compiled-copy");
        let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
        let jar = format!(
            "#!/bin/bash\n/bin/mkdir -p tla2sany/StandardModules\n\
             for name in \"${{@:4}}\"; do echo '{LINKING}'12 > \"$name\"; done\n"
        );
        script(&root.join("jar"), &jar);
        script(
            &root.join("quint"),
            "#!/bin/bash\n: > \"$QUINT_HOME/entered\"\n",
        );
        let mut case = Command::new(std::env::current_exe().expect("the test executable"));
        case.env("PATH", &root).env("QUINT_HOME", &root);
        return rerun(case, module_path!(), NAME, START);
    }
    let root = PathBuf::from(std::env::var_os("QUINT_HOME").expect("the stand-ins' directory"));
    let (quint, made, said) = (root.join("quint"), root.join("made"), root.join("said"));
    let args = [
        "--quint".into(),
        quint.clone().into(),
        "--output".into(),
        made.clone().into(),
    ];
    let stream = File::create(&said).expect("the streams' file is made");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let code = answered(&top, &args, copied, [stream.as_fd(); 2]);
    let wanted = format!(
        "quint-check compiled: {} did not start: {:?}: {}\n",
        quint.display(),
        made.join("suffixClosed/quint.txt"),
        io::Error::from_raw_os_error(libc::EMFILE)
    );
    assert_eq!(
        (code, fs::read_to_string(&said).expect("the lines")),
        (1, wanted)
    );
    assert!(!root.join("entered").exists(), "Quint was not started");
}
