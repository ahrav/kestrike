//! The lane script's reads of Cargo's JSON messages, one message a line: the dependency file of
//! the kernel crate's library and the executables a build names. A line that opens with `{` is
//! a message, and every other line belongs to the build's own output.

use std::ffi::OsStr;
use std::path::Path;

use crate::genmc::input::{contains, read_replaced};
use crate::json::{self, Object, Value};
use crate::python::{same, truthy, type_name};
use crate::text::{Text, newlines};
use crate::tools::json_field::document::{
    Stop, get, iterate, members, parse, print, printing, read, string, utf8,
};

fn equals(value: Option<&Value>, text: &str) -> bool {
    matches!(value, Some(Value::String(held)) if *held == text)
}

/// The lines of `text` with their line ends, where `\r\n` and a lone `\r` each end a line as
/// `\n` does.
fn lines(text: String) -> Vec<String> {
    newlines(text)
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect()
}

/// `path` with its last name replaced by `name`, in the form Python's `pathlib` writes: empty
/// and `.` components dropped, `..` kept, exactly two leading slashes kept and any other count
/// of them as one.
fn with_name(path: &Text, name: &Text) -> Text {
    let slash = u32::from(b'/');
    let codes: Vec<u32> = path.code_points().collect();
    let root = match codes.iter().take_while(|&&code| code == slash).count() {
        0 => "",
        2 => "//",
        _ => "/",
    };
    let dot = [u32::from(b'.')];
    let mut names: Vec<Text> = codes
        .split(|&code| code == slash)
        .filter(|part| !part.is_empty() && *part != dot)
        .map(|part| Text::from_code_points(part.iter().copied()).expect("code points of a text"))
        .collect();
    names.pop();
    names.push(name.clone());
    let mut written = Text::from(root);
    written.push_text(&Text::join("/", &names));
    written
}

/// The dependency file beside the one library artifact of the kernel crate that the messages
/// of `file` name with the ending `ending`, `.rlib` or `.rmeta`: [`unit_record`] over the file's
/// text for the target named `kestrike` with `lib` among its kinds, whatever the message's
/// `fresh` reads. The file is read as UTF-8 with each ill-formed sequence replaced.
///
/// # Errors
///
/// `library_record` refuses a file that cannot be read and what [`unit_record`] refuses.
pub fn library_record(file: &OsStr, ending: &str) -> Result<Result<String, usize>, Stop> {
    let text = read_replaced(Path::new(file))
        .map_err(|error| Stop::refused(format!("{}: {error}", Path::new(file).display())))?;
    let library = Unit {
        name: "kestrike",
        kind: "lib",
        ending,
        compiled: false,
    };
    unit_record(text, &library)
}

/// The unit of a build whose artifact message names a dependency file.
pub struct Unit<'u> {
    /// The target's name.
    pub name: &'u str,
    /// A kind that stands among the target's kinds.
    pub kind: &'u str,
    /// The ending of the artifact's file name: `.rlib` or `.rmeta`.
    pub ending: &'u str,
    /// Whether a message counts only where its `fresh` is the boolean false, which is Cargo's
    /// word that the compiler ran for the unit in this build.
    pub compiled: bool,
}

/// The dependency file beside the one artifact of `unit` that the messages of `text` name: the
/// artifact's path with its last name cut of `lib` and the ending and given `.d`. A message
/// counts where its reason is `compiler-artifact`, its target has the unit's name and the
/// unit's kind among its kinds, its profile is no test's and, for a unit that asks a compiled
/// artifact, its `fresh` is false. A line that opens with `{` and is no JSON is passed over.
///
/// # Errors
///
/// `unit_record` returns `Err` with the count of artifacts where the messages name another
/// count than one, for the caller to word. It refuses a message
/// nested past the reader's depth, a counted message's target that is no object, and one
/// without a profile's `test` or without `filenames` of strings.
pub fn unit_record(text: String, unit: &Unit<'_>) -> Result<Result<String, usize>, Stop> {
    let mut found = Vec::new();
    let empty = Value::Object(Object::new());
    for line in lines(text) {
        if !line.starts_with('{') {
            continue;
        }
        let message = match json::parse(&line) {
            Ok(message) => message,
            Err(error) if error.reason() == json::DEPTH_REASON => {
                return Err(Stop::refused(error.to_string()));
            }
            Err(_) => continue,
        };
        let target = match get(&message, "target")? {
            Some(target) if truthy(target) => target,
            _ => &empty,
        };
        if !equals(get(&message, "reason")?, "compiler-artifact")
            || !equals(get(target, "name")?, unit.name)
        {
            continue;
        }
        let kind = Value::String(Text::from(unit.kind));
        let of_kind = match get(target, "kind")? {
            Some(kinds) => contains(kinds, "the target's kinds", &kind, unit.kind)
                .map_err(|error| Stop::refused(error.to_string()))?,
            None => false,
        };
        if !of_kind || truthy(members(&message, &["profile", "test"])?) {
            continue;
        }
        if unit.compiled && !matches!(get(&message, "fresh")?, Some(Value::Bool(false))) {
            continue;
        }
        let names = members(&message, &["filenames"])?;
        for name in iterate(names, "the artifact's file names")?.iter() {
            let name = string(name, "an artifact's file name")?;
            if name.ends_with(&Text::from(unit.ending)) {
                found.push(name.clone());
            }
        }
    }
    let [artifact] = found.as_slice() else {
        return Ok(Err(found.len()));
    };
    let (_, last) = artifact.rpartition(b'/');
    let codes: Vec<u32> = last.code_points().collect();
    let stem = codes
        .get(3..codes.len().saturating_sub(unit.ending.len()))
        .unwrap_or(&[]);
    let mut name = Text::from_code_points(stem.iter().copied()).expect("code points of a text");
    name.push_str(".d");
    Ok(Ok(format!("{}\n", utf8(&with_name(artifact, &name))?)))
}

/// The messages of the file at `file`, read as UTF-8: each line that opens with `{`, as JSON.
///
/// # Errors
///
/// `messages` refuses a file that cannot be read or is no UTF-8, and such a line that is no
/// JSON.
fn messages(file: &OsStr) -> Result<Vec<Value>, Stop> {
    lines(read(file)?)
        .iter()
        .filter(|line| line.starts_with('{'))
        .map(|line| parse(line, "a message"))
        .collect()
}

/// The one executable that the messages of `file` name for a test build of the target
/// `kestrike`, on a line, or an empty line where they name none or several. A message counts
/// where its reason is `compiler-artifact`, it names an executable, its target's name is
/// `kestrike` and its profile is a test's.
///
/// # Errors
///
/// `test_executable` refuses what [`messages`] refuses, a counted message without a target's
/// `name` or a profile's `test`, and an executable that is a list or an object.
pub fn test_executable(file: &OsStr) -> Result<String, Stop> {
    let mut found: Vec<&Value> = Vec::new();
    let messages = messages(file)?;
    for message in &messages {
        let executable = match get(message, "executable")? {
            Some(executable) if truthy(executable) => executable,
            _ => continue,
        };
        if !equals(get(message, "reason")?, "compiler-artifact")
            || !equals(Some(members(message, &["target", "name"])?), "kestrike")
            || !truthy(members(message, &["profile", "test"])?)
        {
            continue;
        }
        if matches!(executable, Value::Array(_) | Value::Object(_)) {
            return Err(Stop::refused(format!(
                "an executable is a {}, which names no file",
                type_name(executable)
            )));
        }
        if !found.iter().any(|held| same(held, executable)) {
            found.push(executable);
        }
    }
    match found.as_slice() {
        [executable] => printing(|out| print(out, &[executable], " ")),
        _ => Ok("\n".to_owned()),
    }
}

/// Each executable that the messages of `file` name for the target `name`, one a line in the
/// messages' order. A line that does not open with `{` counts as a message with no member.
///
/// # Errors
///
/// `target_executables` refuses what [`messages`] refuses and a message whose `target` is no
/// object, behind the lines of the messages ahead of it.
pub fn target_executables(file: &OsStr, name: &str) -> Result<String, Stop> {
    let text = read(file)?;
    let empty = Value::Object(Object::new());
    printing(|out| {
        for line in lines(text) {
            if !line.starts_with('{') {
                continue;
            }
            let message = parse(&line, "a message")?;
            let target = get(&message, "target")?.unwrap_or(&empty);
            if !equals(get(target, "name")?, name) {
                continue;
            }
            if let Some(executable) = get(&message, "executable")?.filter(|found| truthy(found)) {
                print(out, &[executable], " ")?;
            }
        }
        Ok(())
    })
}
