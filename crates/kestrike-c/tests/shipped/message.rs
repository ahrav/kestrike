//! The messages a Cargo build prints as JSON, and the shared library they
//! name.

use std::path::{Path, PathBuf};

use super::LIBRARY;
use super::json::{Json, parsed};

/// Whether `message` is the artifact message of the crate's own library:
/// a `compiler-artifact` whose `manifest_path` is `manifest` and whose
/// `target` is of the kind `cdylib` alone and of the name `kestrike_c`.
fn artifact(message: &Json, manifest: &Path) -> bool {
    let target = message.member("target");
    let kinds = target.and_then(|target| target.member("kind"));
    message.text("reason") == Some("compiler-artifact")
        && message.text("manifest_path").map(Path::new) == Some(manifest)
        && target.and_then(|target| target.text("name")) == Some("kestrike_c")
        && kinds == Some(&Json::List(vec![Json::Text("cdylib".to_owned())]))
}

/// The path of the crate's shared library as `messages` name it, the lines
/// a Cargo invocation for the manifest `manifest` printed as JSON. Each
/// line is read whole as one value of JSON, so a list cut short names
/// nothing and two names of a list are two, however they are spaced. The
/// library is the one file whose name ends in `.so` among the `filenames`
/// of the messages that are the crate's own ([`artifact`]), and that file's
/// name is [`LIBRARY`]: a build that leaves the library under another name
/// is refused here. Cargo
/// prints a unit's message whether it compiled the unit or found it built.
///
/// Fails, with the line, where a line is no value of JSON; and, with the
/// crate's own messages, where they name no such file or more than one,
/// and where the one file's name is another than [`LIBRARY`].
pub fn named(messages: &str, manifest: &Path) -> Result<PathBuf, String> {
    let other = |named: &str, lines: &[&str]| {
        let lines = lines.join("\n");
        format!("the build's messages name {named} as the shared library: {lines}")
    };
    let (mut own, mut libraries) = (Vec::new(), Vec::new());
    for line in messages.lines().filter(|line| !line.is_empty()) {
        let message = parsed(line).ok_or_else(|| other("a line that is no JSON", &[line]))?;
        if !artifact(&message, manifest) {
            continue;
        }
        own.push(line);
        let Some(Json::List(files)) = message.member("filenames") else {
            return Err(other("no list of files", &own));
        };
        for file in files {
            let Json::Text(file) = file else {
                return Err(other("a file that is no string", &own));
            };
            libraries.extend(file.ends_with(".so").then(|| PathBuf::from(file)));
        }
    }
    match <[PathBuf; 1]>::try_from(libraries) {
        Ok([library]) if library.file_name() == Some(LIBRARY.as_ref()) => Ok(library),
        Ok([library]) => {
            let named = format!(
                "{}, a file of another name than `{LIBRARY}`,",
                library.display()
            );
            Err(other(&named, &own))
        }
        Err(libraries) => {
            let named = format!("{} files whose name ends in `.so`", libraries.len());
            Err(other(&named, &own))
        }
    }
}
