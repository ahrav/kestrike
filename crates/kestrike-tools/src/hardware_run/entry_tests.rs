use std::path::Path;

use super::relative;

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
