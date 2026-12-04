use std::path::Path;

use super::{Said, relative};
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
