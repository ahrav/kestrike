use std::path::Path;

use super::{Said, made, relative};
use crate::args::Parsed;
use crate::hardware_run::options::parsed;
use crate::paths::tests::Scratch;
use crate::text::Text;

#[test]
fn a_path_is_written_relative_to_the_working_directory_as_relpath_writes_it() {
    for (path, start, wanted) in [
        ("/a/b/artifacts", "/a/b", "artifacts"),
        ("/a/b/target/hardware", "/a/b", "target/hardware"),
        ("/a/artifacts", "/a/b/tree", "../../artifacts"),
        ("/a/b", "/a/b", "."),
        ("/", "/a", ".."),
        ("/a/bc", "/a/b", "../bc"),
    ] {
        assert_eq!(
            relative(Path::new(path), Path::new(start)).to_string(),
            wanted,
            "{path} from {start}"
        );
    }
}

#[test]
fn a_terminal_takes_each_line_as_it_is_said_and_another_stream_takes_all_at_the_end() {
    let mut terminal = Vec::new();
    let mut said = Said::new(&mut terminal, true);
    said.line(&Text::from("one")).expect("the line is written");
    assert_eq!(said.out.as_slice(), b"one\n");
    said.line(&Text::from("two")).expect("the line is written");
    said.finish().expect("the stream is flushed");
    assert_eq!(terminal, b"one\ntwo\n");
    let mut pipe = Vec::new();
    let mut said = Said::new(&mut pipe, false);
    said.line(&Text::from("one")).expect("the line is kept");
    said.line(&Text::from("two")).expect("the line is kept");
    assert!(said.out.is_empty(), "nothing is written ahead of the end");
    said.finish().expect("the lines are written");
    assert_eq!(pipe, b"one\ntwo\n");
}

#[test]
fn the_made_role_holds_the_process_s_environment_with_the_file_s_pairs_over_it() {
    let os = |text: &str| std::ffi::OsString::from(text);
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = Scratch::new("hardware-run-made");
    let file = scratch.0.join("owner.env");
    std::fs::write(&file, "KESTRIKE_MAPPINGS=/file\nKESTRIKE_NEW=1\n")
        .expect("the file is written");
    let environ = vec![
        (os("KESTRIKE_MAPPINGS"), os("/process")),
        (os("KESTRIKE_KEPT"), os("process")),
    ];
    let options = |environment: Option<&Path>| {
        let mut arguments: Vec<std::ffi::OsString> = [
            "--platform",
            "aarch64-r8gb-8xlarge-ebs",
            "--profile",
            "spdk-volume",
            "--role",
            "owner",
            "--artifacts",
        ]
        .into_iter()
        .map(os)
        .collect();
        arguments.push(scratch.0.clone().into_os_string());
        if let Some(path) = environment {
            arguments.push(os("--environment"));
            arguments.push(path.as_os_str().to_os_string());
        }
        match parsed(&top, &arguments) {
            Parsed::Run(options) => options,
            _ => panic!("the arguments parse"),
        }
    };
    let held = |environment: Option<&Path>| match made(&options(environment), &environ) {
        Ok(made) => made.environment().clone(),
        Err(short) => panic!("the role is made, not {short:?}"),
    };
    assert_eq!(
        held(Some(&file)),
        vec![
            (os("KESTRIKE_MAPPINGS"), os("/file")),
            (os("KESTRIKE_KEPT"), os("process")),
            (os("KESTRIKE_NEW"), os("1")),
        ]
    );
    assert_eq!(held(None), environ);
}
