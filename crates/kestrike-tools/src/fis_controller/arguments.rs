//! The readers of the durations the command line names: [`spelled_seconds`] for a duration of zero or
//! more seconds, and [`positive_seconds`] for the pause between polls that every retry loop sleeps
//! before its next call.

use crate::hardware_lane::{Error, finite_seconds};
use crate::python::ascii_digits;
use crate::text::{Text, text};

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
        Error::Refused(sentence) => {
            let (shown, given) = (Text::from(spelled.repr()), Text::from(text.repr()));
            Error::Refused(sentence.replace(&shown, &given))
        }
        other => other,
    })
}

/// `positive_seconds` reads a duration above zero as [`spelled_seconds`] reads seconds.
///
/// # Errors
///
/// The errors of [`spelled_seconds`], [`Error::NoNumber`] and [`Error::Refused`], then [`Error::Refused`]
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
