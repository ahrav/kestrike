use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::Path;

use super::{PROFILES, cases, properties};
use crate::json::{self, Object, Value};
use crate::text::Text;

pub(super) fn emitted(stream: &mut dyn Write, bytes: &[u8], code: u8) -> u8 {
    stream
        .write_all(bytes)
        .and_then(|()| stream.flush())
        .map_or(120, |()| code)
}

pub(crate) fn run(top: &Path, args: &[OsString]) -> Option<u8> {
    let [first, rest @ ..] = args else {
        return None;
    };
    let word @ ("profiles" | "cases" | "properties") = first.to_str()? else {
        return None;
    };
    let outcome = crate::stream::catch_file_size_signal()
        .map_err(|e| e.to_string())
        .and_then(|()| {
            let string = |text: &str| Value::String(Text::from(text));
            match (word, rest) {
                ("profiles", []) => Ok(Value::Array(
                    PROFILES.iter().map(|(name, _)| string(name)).collect(),
                )),
                ("cases", []) => {
                    let mut outcomes = Object::new();
                    for case in cases() {
                        outcomes.insert(case.name, string(&case.expected));
                    }
                    Ok(Value::Object(outcomes))
                }
                ("properties", [name]) => properties::document(top, name, &cases()),
                ("properties", _) => Err("properties needs one .tla file name".to_owned()),
                _ => Err(format!("{word} takes no arguments")),
            }
        });
    Some(match outcome {
        Ok(value) => emitted(
            &mut crate::stream::Unbuffered(io::stdout().as_fd()),
            format!("{}\n", json::line(&value)).as_bytes(),
            0,
        ),
        Err(error) => emitted(
            &mut crate::stream::Unbuffered(io::stderr().as_fd()),
            format!("tla-check: {error}\n").as_bytes(),
            2,
        ),
    })
}
