//! A package's injection fixes its class, and the class names the line that `measure` reads the injection from.
//! Each printed line's detail has one shape, compiled once and anchored at both ends of the detail.

use std::sync::LazyLock;

use regex::Regex;

use crate::classes;
use crate::text::Text;

/// The injection determines the package's class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Injection {
    /// `controller-disable`, of the class `controller-reset`.
    ControllerDisable,
    /// `sigkill`, of the class `process-kill`.
    Sigkill,
}

impl Injection {
    /// The injection whose manifest name equals `text` exactly; a class label names none.
    pub fn named(text: &Text) -> Option<Self> {
        [Self::ControllerDisable, Self::Sigkill]
            .into_iter()
            .find(|injection| *text == injection.name())
    }

    /// The manifest name, the text [`Injection::named`] takes; [`Injection::label`] names the line.
    pub fn name(self) -> &'static str {
        match self {
            Self::ControllerDisable => "controller-disable",
            Self::Sigkill => "sigkill",
        }
    }

    /// The package's class, which also names the line that observes the injection.
    pub fn label(self) -> &'static str {
        match self {
            Self::ControllerDisable => "controller-reset",
            Self::Sigkill => "process-kill",
        }
    }

    pub(super) fn shape(self) -> &'static Regex {
        match self {
            Self::ControllerDisable => &CONTROLLER_DISABLE,
            Self::Sigkill => &SIGKILL,
        }
    }
}

/// The names of the three lines `measure` reads beside the injection's line, in the order it reads them.
pub const WITNESS: [&str; 3] = ["retained", "residual", "persisted"];

/// The signed residuals of the residual line, in the line's order.
pub(super) const RESIDUALS: [&str; 7] = [
    "filling",
    "reserved-bytes",
    "pending-marks",
    "escrow-units",
    "quarantined",
    "resident-slots",
    "retired-slots",
];
/// The unsigned retirement counts that follow the residuals on the residual line.
pub(super) const RETIREMENT: [&str; 2] = ["retired-bytes", "waste"];

const N: &str = "[0-9]{1,20}";

fn captured() -> String {
    format!(
        "captured slot [0-9]{{1,10}} session {N} capture [0-9]{{1,10}} units [0-9]{{1,10}} entries {N}"
    )
}

fn anchored(pattern: &str) -> Regex {
    classes::compiled(&format!(r"\A(?:{pattern})\z"))
}

/// Groups 1 to 5 are the slot, session, capture, units and entries of a captured checkpoint.
pub(super) static CAPTURED_FIELDS: LazyLock<Regex> = LazyLock::new(|| {
    anchored(&format!(
        "captured slot ({N}) session ({N}) capture ({N}) units ({N}) entries ({N})"
    ))
});

/// Groups 1 to 3 are the CC register, the CSTS register and the checkpoint the injection followed.
static CONTROLLER_DISABLE: LazyLock<Regex> = LazyLock::new(|| {
    anchored(&format!(
        "cc 0x([0-9a-f]{{1,8}}) csts 0x([0-9a-f]{{1,8}}) after ({})",
        captured()
    ))
});

/// Groups 1 to 3 are the signal, the process id and the checkpoint the injection followed.
static SIGKILL: LazyLock<Regex> = LazyLock::new(|| {
    anchored(&format!(
        "signal ([0-9]{{1,3}}) pid ([0-9]{{1,10}}) after ({})",
        captured()
    ))
});

pub(super) static RETAINED: LazyLock<Regex> = LazyLock::new(|| {
    anchored(&format!(
        concat!(
            "S (?P<served>{N})/(?P<eligible>{N}) bytes (?P<bytes>{N}) wrong (?P<wrong>{N}) ",
            "eligible-bytes (?P<eligible_bytes>{N}) unaffected-bytes (?P<unaffected_bytes>{N}|unmeasured) ",
            "affected-bytes (?P<affected_bytes>{N}|unmeasured) damaged-units (?P<damaged_units>{N}) ",
            "omitted (?P<omitted>{N}) installed (?P<installed>{N}) covered-miss (?P<covered_miss>true|false) ",
            "reserved (?P<reserved>{N}) overlapping (?P<overlapping>{N}) first-hit-us (?P<first_hit_us>{N}|none) ",
            "session 0x(?P<session>[0-9a-f]{{1,16}}) over checkpoint session 0x(?P<checkpoint_session>[0-9a-f]{{1,16}}) ",
            "authority (?P<authority>[!-~]+) coverage (?P<coverage>[!-~]+) episode (?P<episode>[!-~]+)"
        ),
        N = N
    ))
});

/// Groups 1 to 7 are the residuals of [`RESIDUALS`] and groups 8 and 9 the counts of [`RETIREMENT`].
pub(super) static RESIDUAL: LazyLock<Regex> = LazyLock::new(|| {
    let signed = RESIDUALS.iter().map(|name| format!("{name} ([+-]{N})"));
    let counts = RETIREMENT.iter().map(|name| format!("{name} ({N})"));
    anchored(&signed.chain(counts).collect::<Vec<_>>().join(" "))
});

/// Groups 1 to 3 are the captured checkpoint, the installed count and the omitted count.
pub(super) static PERSISTED: LazyLock<Regex> =
    LazyLock::new(|| anchored(&format!("({}) installed ({N}) omitted ({N})", captured())));

#[cfg(test)]
#[path = "shapes_tests.rs"]
mod tests;
