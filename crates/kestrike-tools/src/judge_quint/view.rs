//! `NativeView` adapts case declarations and verdicts to receipt judgment.

use std::cell::OnceCell;
use std::collections::TryReserveError;
use std::io;
use std::path::{Path, PathBuf};

use super::models::rebuilt;
use super::result::RunnerView;
use crate::genmc::refusal::Error;
use crate::json::{Integer, Object, Value};
use crate::judge_tlc::{DeclaredJar, JarRegistry, jar_registry};
use crate::quint_check::{
    Case, DISPATCH, LoadedCases, REPLAY_TRACES, Refusal, Refused, SessionModel, judge, read_model,
    session, session_argv,
};
use crate::text::{Text, try_format};

pub(super) struct NativeView {
    top: PathBuf,
    jar: OnceCell<Result<JarRegistry, Error>>,
    source: PathBuf,
    model: PathBuf,
    loaded: Result<LoadedCases<'static>, Refusal>,
    session: SessionModel,
    constants: Value,
}

impl NativeView {
    pub(super) fn load(top: &Path) -> Result<Self, Error> {
        let source = top.join("quint");
        let path = source.join(session::MODEL);
        let value = |refusal: crate::quint_check::Refusal| Error::Value(refusal.to_string());
        let loaded = DISPATCH.load_cases(&source);
        let session = match &loaded {
            Ok(loaded) => {
                let model = loaded
                    .model("session")
                    .ok_or_else(|| Error::Value("the load holds no session model".into()))?;
                SessionModel::new(model, &path).map_err(value)?
            }
            Err(_) => {
                let model = read_model(&path).map_err(value)?;
                SessionModel::new(&model, &path).map_err(value)?
            }
        };
        let constants = Value::Object(object(session::CONSTANTS.iter().copied()));
        Ok(Self {
            top: top.to_path_buf(),
            jar: OnceCell::new(),
            source,
            model: path,
            loaded,
            session,
            constants,
        })
    }

    pub(super) fn cases(&self) -> Result<&[Case], Error> {
        Ok(self.listed()?.cases())
    }

    fn listed(&self) -> Result<&LoadedCases<'static>, Error> {
        self.loaded
            .as_ref()
            .map_err(|refusal| Error::Value(refusal.to_string()))
    }

    pub(super) fn runner_constants(&self) -> &Value {
        &self.constants
    }

    fn held(&self, what: &str, names: &[String]) -> Result<Vec<String>, Error> {
        let copied = || -> Result<Vec<String>, TryReserveError> {
            let mut held = Vec::new();
            held.try_reserve_exact(names.len())?;
            for name in names {
                let mut copy = String::new();
                copy.try_reserve_exact(name.len())?;
                copy.push_str(name);
                held.push(copy);
            }
            Ok(held)
        };
        copied().map_err(|_| {
            let path = self.model.display();
            let kind = io::ErrorKind::OutOfMemory;
            let named = try_format(format_args!("{path}: out of memory for the model's {what}"));
            Error::Os(named.map_or_else(|_| kind.into(), |named| io::Error::new(kind, named)))
        })
    }

    fn jar_registry(&self) -> Result<&JarRegistry, &Error> {
        self.jar.get_or_init(|| jar_registry(&self.top)).as_ref()
    }
}

fn object<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Object {
    let mut result = Object::new();
    for (key, value) in pairs {
        result.insert(key, Value::String(value.into()));
    }
    result
}

impl RunnerView for NativeView {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let words = self
            .listed()?
            .command(case, quint.as_os_str(), directory, port)
            .map_err(|refusal| Error::Value(refusal.to_string()))?;
        Ok(words.iter().map(|word| Text::from_os(word)).collect())
    }

    fn inputs(&self, case: &Case) -> Result<Vec<(String, String)>, Error> {
        DISPATCH
            .inputs(case, &self.source)
            .map_err(|refusal| Error::Value(refusal.to_string()))
    }

    fn judge(&self, case: &Case, log: &str, returncode: &Integer) -> Result<Object, Error> {
        let status = Value::Integer(returncode.clone());
        judge(&DISPATCH, case, log, &status, &self.session).map_err(|error| match error {
            Refused::Mismatch(text) | Refused::Incomplete(text) => Error::Runtime(text),
            Refused::Value(text) => Error::Value(text),
            Refused::Key(text) => Error::Key(text),
        })
    }

    fn constants(&self, case: &Case) -> Result<Object, Error> {
        DISPATCH
            .stated_constants(case)
            .map_err(|refusal| Error::Value(refusal.to_string()))
    }
    fn stated(&self, case: &Case) -> Result<(&'static str, Object), Error> {
        DISPATCH
            .stated(case)
            .map_err(|refusal| Error::Value(refusal.to_string()))
    }

    fn tools_jar(&self) -> Result<DeclaredJar, Error> {
        let declared = self
            .jar_registry()
            .and_then(|registry| registry.jar.as_ref());
        declared.cloned().map_err(rebuilt)
    }

    fn tools_registry(&self) -> Result<String, Error> {
        let registry = self.jar_registry().map_err(rebuilt)?;
        Ok(registry.digest.clone())
    }

    fn replays(&self, case: &Case) -> Result<bool, Error> {
        DISPATCH
            .replay_steps(case)
            .map(|steps| steps.is_some())
            .map_err(|refusal| Error::Value(refusal.to_string()))
    }

    fn replay_traces(&self) -> u64 {
        REPLAY_TRACES
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        self.held("actions", self.session.actions())
    }

    fn samples(&self) -> String {
        session_argv::SAMPLES.into()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        self.held("witnesses", self.session.witnesses())
    }
}
