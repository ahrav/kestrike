//! The two JSON forms of the tool: the recording `write` reads and the record it writes beside the
//! profile.
//!
//! A recording is an object with the members `commit`, 40 hexadecimal digits, and `programs`, a
//! list. A program holds `program`, `command`, `source`, `host` and `drive`, each a text; `phases`,
//! a list of objects with a text `phase` and a count `seconds`; `profiles`, a list of the paths of
//! its raw profiles; and, where `source` is `outside`, a text `ground` ahead of `host`, the reason
//! the program is none of the repository. The members stand in that order, and every other member,
//! and a repeated one, is refused.
//!
//! The record holds `sha256`, `compiler` and `commit`, the recording's `programs` without their
//! `profiles`, and `builds`: for each build its programs, its path of the kernel crate and what
//! each recorded program gave it. Each member stands on a line of its own, so the kernel crate's
//! build script finds the compiler in the one line `"compiler": "VALUE",`.

use std::path::PathBuf;

use kestrike_tools::json::{self, Integer, Object, Text, Value};

use super::carry::{Build, Carried, Program};

/// `text` returns the member `key` of `object` where it is a text that is not empty; `of` names
/// the object in the error.
pub fn text<'a>(object: &'a Object, key: &str, of: &str) -> Result<&'a str, String> {
    match object.get(key) {
        Some(Value::String(value)) => value.to_str().filter(|value| !value.is_empty()),
        _ => None,
    }
    .ok_or_else(|| format!("{of} holds no text {key}"))
}

fn keyed(object: &Object, keys: &[&str], of: &str) -> Result<(), String> {
    let held: Vec<String> = object.iter().map(|(key, _)| key.to_string()).collect();
    match held.iter().eq(keys) {
        true => Ok(()),
        false => Err(format!(
            "{of} holds the members {held:?} where {keys:?} stand"
        )),
    }
}

/// One program of a recording: the members the record keeps and the paths of its raw profiles.
pub type Stated = (Object, Vec<PathBuf>);

/// `recording` reads the text of a recording and returns its commit and its programs.
pub fn recording(text_of: &str) -> Result<(String, Vec<Stated>), String> {
    let Ok(Value::Object(root)) = json::parse_unique(text_of) else {
        return Err("the recording is no JSON object with distinct members".to_owned());
    };
    keyed(&root, &["commit", "programs"], "the recording")?;
    let commit = text(&root, "commit", "the recording")?;
    if commit.len() != 40
        || !commit
            .bytes()
            .all(|byte| b"0123456789abcdef".contains(&byte))
    {
        return Err(format!(
            "the recording's commit {commit:?} is no 40 hexadecimal digits"
        ));
    }
    let Some(Value::Array(listed)) = root.get("programs") else {
        return Err("the recording's programs are no list".to_owned());
    };
    let mut programs = Vec::new();
    for program in listed {
        let Value::Object(program) = program else {
            return Err("a program of the recording is no object".to_owned());
        };
        let name = text(program, "program", "a program")?;
        let of = format!("the program {name}");
        let outside = text(program, "source", &of)? == "outside";
        let mut keys = vec!["program", "command", "source"];
        keys.extend(outside.then_some("ground"));
        keys.extend(["host", "drive", "phases", "profiles"]);
        keyed(program, &keys, &of)?;
        for key in &keys[1..keys.len() - 2] {
            text(program, key, &of)?;
        }
        if !outside && text(program, "source", &of)? != "repository" {
            return Err(format!(
                "{of} has a source other than repository and outside"
            ));
        }
        let Some(Value::Array(phases)) = program.get("phases") else {
            return Err(format!("{of} holds no list phases"));
        };
        for phase in phases {
            let Value::Object(phase) = phase else {
                return Err(format!("a phase of {of} is no object"));
            };
            keyed(phase, &["phase", "seconds"], &format!("a phase of {of}"))?;
            text(phase, "phase", &format!("a phase of {of}"))?;
            match phase.get("seconds") {
                Some(Value::Integer(seconds)) if *seconds >= Integer::from(0_u64) => {}
                _ => return Err(format!("a phase of {of} holds no count of seconds")),
            }
        }
        let mut profiles = Vec::new();
        match program.get("profiles") {
            Some(Value::Array(paths)) if !paths.is_empty() => {
                for path in paths {
                    let Value::String(path) = path else {
                        return Err(format!("a profile of {of} is no text"));
                    };
                    let path = path
                        .to_os()
                        .ok_or_else(|| format!("a profile of {of} is no path"))?;
                    profiles.push(PathBuf::from(path));
                }
            }
            _ => return Err(format!("{of} holds no list of its profiles")),
        }
        let mut stated = program.clone();
        stated.remove("profiles");
        programs.push((stated, profiles));
    }
    match programs.is_empty() {
        true => Err("the recording holds no program".to_owned()),
        false => Ok((commit.to_owned(), programs)),
    }
}

fn texts(items: impl IntoIterator<Item = impl AsRef<str>>) -> Value {
    let items = items.into_iter();
    Value::Array(
        items
            .map(|item| Value::String(Text::from(item.as_ref())))
            .collect(),
    )
}

/// `record` returns the record's text: the profile's digest, the compiler, the commit, the
/// programs as the recording states them, and for each build its programs, its path of the kernel
/// crate and what each recorded program gave it.
pub fn record(
    digest: &str,
    compiler: &str,
    commit: &str,
    programs: &[Program],
    builds: &[Build],
    given: &[Vec<Carried>],
) -> Result<String, String> {
    let mut root = Object::new();
    for (key, value) in [
        ("sha256", digest),
        ("compiler", compiler),
        ("commit", commit),
    ] {
        root.insert(key, Value::String(Text::from(value)));
    }
    let stated = programs
        .iter()
        .map(|program| Value::Object(program.stated.clone()));
    root.insert("programs", Value::Array(stated.collect()));
    let mut listed = Vec::new();
    for (build, given) in builds.iter().zip(given) {
        let of = build.programs.join(" and ");
        let mut entry = Object::new();
        entry.insert("programs", texts(&build.programs));
        entry.insert(
            "crate",
            Value::String(Text::from(build.places.kernel(&of)?)),
        );
        let carried = given.iter().map(|carried| {
            let mut entry = Object::new();
            entry.insert(
                "program",
                Value::String(Text::from(carried.program.as_str())),
            );
            entry.insert("crate", Value::String(Text::from(carried.from.as_str())));
            for (key, count) in [("functions", carried.functions), ("left", carried.left)] {
                entry.insert(key, Value::Integer(Integer::from(count)));
            }
            let pairs = carried.instances.iter().map(|(from, to)| texts([from, to]));
            entry.insert("instances", Value::Array(pairs.collect()));
            Value::Object(entry)
        });
        entry.insert("carried", Value::Array(carried.collect()));
        listed.push(Value::Object(entry));
    }
    root.insert("builds", Value::Array(listed));
    Ok(format!(
        "{}\n",
        json::indented_in_order(&Value::Object(root))
    ))
}
