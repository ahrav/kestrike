//! [`ServedView`] is the judge's [`RunnerView`] over the runner's child process of
//! [`Served`]: each answer about a case comes from `quint/check.py`, loaded once by that child.

use std::cell::RefCell;
use std::path::Path;

use super::result::RunnerView;
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::json::{Integer, Object, Value};
use crate::quint_check::Case;
use crate::quint_check::served::Served;
use crate::text::Text;

pub struct ServedView {
    served: RefCell<Served>,
    /// The last answer of the child's `case` word, under its case's name, which `constants` and
    /// `replays` both read.
    last: RefCell<Option<(String, Object)>>,
    constants: Value,
    replay_traces: u64,
    replay_actions: Vec<String>,
    samples: String,
    witnesses: Vec<String>,
}

fn shaped(what: &str) -> Error {
    Error::Type(format!("the runner's {what} has another form"))
}

fn strings(value: Option<&Value>, what: &str) -> Result<Vec<String>, Error> {
    let Some(Value::Array(items)) = value else {
        return Err(shaped(what));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => text.to_str().map(str::to_owned).ok_or_else(|| shaped(what)),
            _ => Err(shaped(what)),
        })
        .collect()
}

impl ServedView {
    /// `start` starts the runner's child for the checkout at `top` with `environ` and reads the
    /// runner's constants from it.
    ///
    /// # Errors
    ///
    /// `start` returns the errors of [`Served::start`] and of the child's answer, and
    /// [`Error::Type`] for constants of another form than the judge reads: `CONSTANTS` of any
    /// value, `REPLAY_TRACES` an integer that fits `u64`, `SAMPLES` a text, and `REPLAY_ACTIONS`
    /// and `WITNESSES` arrays of texts.
    pub fn start(top: &Path, environ: &Environ) -> Result<Self, Error> {
        let mut served = Served::start(top, environ)?;
        let Value::Object(mut answer) = served.constants()? else {
            return Err(shaped("constants"));
        };
        let replay_traces = match answer.get("REPLAY_TRACES") {
            Some(Value::Integer(count)) => count
                .to_string()
                .parse()
                .map_err(|_| shaped("REPLAY_TRACES"))?,
            _ => return Err(shaped("REPLAY_TRACES")),
        };
        let samples = match answer.get("SAMPLES") {
            Some(Value::String(text)) => text.to_string(),
            _ => return Err(shaped("SAMPLES")),
        };
        Ok(Self {
            replay_traces,
            replay_actions: strings(answer.get("REPLAY_ACTIONS"), "REPLAY_ACTIONS")?,
            samples,
            witnesses: strings(answer.get("WITNESSES"), "WITNESSES")?,
            constants: answer
                .remove("CONSTANTS")
                .ok_or_else(|| shaped("CONSTANTS"))?,
            served: RefCell::new(served),
            last: RefCell::new(None),
        })
    }

    /// The runner's `CONSTANTS`, which a receipt's bounds hold.
    pub fn runner_constants(&self) -> &Value {
        &self.constants
    }

    fn case(&self, case: &Case) -> Result<Object, Error> {
        let name = case.fields().name.as_str();
        if let Some((held, answer)) = &*self.last.borrow()
            && held == name
        {
            return Ok(answer.clone());
        }
        let Value::Object(answer) = self.served.borrow_mut().case(name)? else {
            return Err(shaped("answer for a case"));
        };
        *self.last.borrow_mut() = Some((name.to_owned(), answer.clone()));
        Ok(answer)
    }
}

impl RunnerView for ServedView {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let answer = self.served.borrow_mut().command(
            &case.fields().name,
            &Text::from_os(quint.as_os_str()),
            &Text::from_os(directory.as_os_str()),
            port,
        )?;
        let Value::Array(words) = answer else {
            return Err(shaped("command"));
        };
        words
            .into_iter()
            .map(|word| match word {
                Value::String(word) => Ok(word),
                _ => Err(shaped("command")),
            })
            .collect()
    }

    fn inputs(&self, case: &Case) -> Result<Vec<(String, String)>, Error> {
        let answer = self.served.borrow_mut().inputs(&case.fields().name)?;
        let Value::Array(pairs) = answer else {
            return Err(shaped("inputs"));
        };
        pairs
            .iter()
            .map(|pair| match strings(Some(pair), "inputs")?.as_slice() {
                [name, text] => Ok((name.clone(), text.clone())),
                _ => Err(shaped("inputs")),
            })
            .collect()
    }

    fn judge(&self, case: &Case, log: &str, returncode: &Integer) -> Result<Object, Error> {
        match self
            .served
            .borrow_mut()
            .judge(&case.fields().name, log, returncode)?
        {
            Value::Object(facts) => Ok(facts),
            _ => Err(shaped("facts")),
        }
    }

    fn constants(&self, case: &Case) -> Result<Object, Error> {
        match self.case(case)?.remove("constants") {
            Some(Value::Object(constants)) => Ok(constants),
            _ => Err(shaped("constants of a case")),
        }
    }

    fn replays(&self, case: &Case) -> Result<bool, Error> {
        match self.case(case)?.get("replays") {
            Some(Value::Bool(replays)) => Ok(*replays),
            _ => Err(shaped("answer for a case")),
        }
    }

    fn replay_traces(&self) -> u64 {
        self.replay_traces
    }

    fn replay_actions(&self) -> Vec<String> {
        self.replay_actions.clone()
    }

    fn samples(&self) -> String {
        self.samples.clone()
    }

    fn witnesses(&self) -> Vec<String> {
        self.witnesses.clone()
    }
}
