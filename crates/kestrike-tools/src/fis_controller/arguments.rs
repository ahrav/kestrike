//! The readers of the durations the command line names: [`spelled_seconds`] for a duration of zero or
//! more seconds, and [`positive_seconds`] for the pause between polls that every retry loop sleeps
//! before its next call.

use crate::hardware_lane::{Error, finite_seconds};
use crate::python::ascii_digits;
use crate::text::{Text, text};

/// The words [`finite_seconds`] writes behind the repr of a duration it refuses.
/// [`spelled_seconds`] writes them behind the repr of the text it was given.
const NO_FINITE_DURATION: &str = " is not a finite duration of zero or more seconds";

/// `plain` returns `text` with each decimal digit recognized by [`ascii_digits`] converted to its
/// ASCII equivalent and each underscore removed. It returns `None` for a text that holds a
/// surrogate, or an underscore without an ASCII digit on both sides after that conversion.
fn plain(text: &Text) -> Option<Text> {
    let digits = ascii_digits(text.to_str()?);
    let bytes = digits.as_bytes();
    let digit = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_digit)
    };
    let joined = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'_')
        .all(|(at, _)| digit(at.checked_sub(1)) && digit(Some(at + 1)));
    joined.then(|| Text::from(digits.replace('_', "")))
}

/// `spelled_seconds` reads a duration of zero or more seconds as [`finite_seconds`] reads the
/// spelling [`plain`] returns, so `6_0` and `٦٠` both read as 60.
///
/// # Errors
///
/// [`Error::NoNumber`] for a text [`plain`] refuses or [`finite_seconds`] reads as no number, and
/// [`Error::Refused`] with the repr of `text` for a value that is not finite or is below 0.
pub(super) fn spelled_seconds(text: &Text) -> Result<f64, Error> {
    let spelled = plain(text).ok_or(Error::NoNumber)?;
    finite_seconds(&spelled).map_err(|error| match error {
        Error::Refused(_) => Error::Refused(text!(text.repr(), NO_FINITE_DURATION)),
        other => other,
    })
}

/// `positive_seconds` reads a duration above zero. It takes each decimal digit of Unicode 13.0
/// outside ASCII as its ASCII digit and an underscore between two digits as no character, and
/// reads the result as [`finite_seconds`] reads seconds. A decimal digit that Unicode assigned
/// later stays as it is, and [`finite_seconds`] refuses the text that holds it.
///
/// # Errors
///
/// [`Error::NoNumber`] for a text that spells no number, [`Error::Refused`] with the repr of the
/// text as given for a value that is not finite or is below 0, then [`Error::Refused`]
/// with the text's repr for zero, `-0.0` included. It reads no file, so it gives no [`Error::System`].
pub fn positive_seconds(text: &Text) -> Result<f64, Error> {
    let seconds = spelled_seconds(text)?;
    if seconds <= 0.0 {
        return Err(Error::Refused(text!(
            text.repr(),
            " is not a duration above zero"
        )));
    }
    Ok(seconds)
}
