use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt, symlink};

use super::{PASS, check, text};
use crate::links::support::Tree;

#[test]
fn a_rust_open_failure_names_the_resolved_file_on_one_line() {
    for name in ["resolved.rs", "resolved\nline\r.rs"] {
        let tree = Tree::declared("rust-read-error");
        let cited = tree.path("crates/planted/item.rs");
        let resolved = cited.with_file_name(name);
        fs::rename(&cited, &resolved).expect("the source takes its resolved name");
        symlink(name, &cited).expect("the citation names the source through a link");
        fs::set_permissions(&resolved, fs::Permissions::from_mode(0o600)).expect("read allowed");
        let pass = check(&tree);
        assert_eq!(
            (pass.status.code(), text(&pass.stdout), text(&pass.stderr)),
            (Some(0), PASS, "")
        );
        fs::set_permissions(&resolved, fs::Permissions::from_mode(0o0)).expect("read denied");
        let seen = File::open(&resolved);
        let output = check(&tree);
        match seen {
            Ok(_) => {
                eprintln!("the open-denial arm is unexercised: mode 000 still opens");
                assert_eq!(
                    (
                        output.status.code(),
                        text(&output.stdout),
                        text(&output.stderr)
                    ),
                    (Some(0), PASS, "")
                );
            }
            Err(error) => {
                assert_eq!(error.raw_os_error(), Some(libc::EACCES));
                let path = kestrike_tools::text::Text::from_os(resolved.as_os_str()).to_string();
                let path = path.replace('\n', "\\n").replace('\r', "\\r");
                let expected = format!(
                    "model-links: tla/Lifecycle.tla action CAbandon anchor 0: crates/planted/item.rs cannot be read: {path}: Permission denied (os error 13)\n"
                );
                assert_eq!(
                    (
                        output.status.code(),
                        text(&output.stdout),
                        text(&output.stderr)
                    ),
                    (Some(2), "", expected.as_str())
                );
            }
        }
    }
}
