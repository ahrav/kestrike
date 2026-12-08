use std::path::Path;

use super::relative;

#[test]
fn relative_walks_up_from_the_start_and_down_to_the_path() {
    for (path, start, expected) in [
        ("/a/b/art", "/a/b", "art"),
        ("/a/b", "/a/b", "."),
        ("/a/art", "/a/b/c", "../../art"),
        ("/x/y", "/a/b", "../../x/y"),
        ("/", "/a", ".."),
    ] {
        let found = relative(Path::new(path), Path::new(start));
        assert_eq!(found, Path::new(expected), "{path} from {start}");
    }
}
