//! The admission of the hardware lane and of the FIS campaign by a completed `agent-checks`
//! run. A lane is admitted only by jobs the run's list names with the conclusion `success`: an
//! absent job, another conclusion and another attempt each refuse it.

use std::ffi::OsStr;

use crate::json::Value;
use crate::python::{equal, int_text, type_name};
use crate::text::Text;
use crate::tools::json_field::document::{Stop, backslashed, iterate, load, members};

/// A job's conclusion and the attempt it ran in, by the job's name.
struct Jobs(Vec<(Value, Value, Value)>);

impl Jobs {
    /// The last job of the list that carries `name`.
    fn get(&self, name: &str) -> Option<(&Value, &Value)> {
        self.0
            .iter()
            .rev()
            .find(|(held, _, _)| matches!(held, Value::String(text) if *text == name))
            .map(|(_, conclusion, attempt)| (conclusion, attempt))
    }

    fn succeeded(&self, name: &str) -> bool {
        self.get(name)
            .is_some_and(|(conclusion, _)| success(conclusion))
    }

    fn succeeded_in(&self, name: &str, attempt: &Value) -> bool {
        self.get(name)
            .is_some_and(|(conclusion, ran)| success(conclusion) && equal(ran, attempt))
    }
}

fn success(conclusion: &Value) -> bool {
    matches!(conclusion, Value::String(text) if *text == "success")
}

/// The line the gate reads: `true` or `false` for the hardware lane, a space, and `true` or
/// `false` for the FIS campaign. Both need `comment-policy` and `preflight` to have succeeded
/// in any attempt. The hardware lane also needs `workspace` to have succeeded in the attempt
/// `attempt`, and the FIS campaign needs `workspace` to have succeeded in any attempt and
/// `fis-controller` in the attempt `attempt`.
///
/// # Errors
///
/// `admission` refuses an `attempt` that is no integer, a file at `jobs` that cannot be read
/// or is no JSON object with a list `jobs`, and a job without `name`, `conclusion` or
/// `run_attempt` or whose name is a list or an object.
pub fn admission(jobs: &OsStr, attempt: Option<&Text>) -> Result<String, Stop> {
    let attempt = attempt.ok_or_else(|| Stop::refused("the environment holds no RUN_ATTEMPT"))?;
    let digits = attempt.to_str().ok_or_else(|| {
        Stop::refused(format!(
            "the attempt {} is no integer",
            backslashed(attempt)
        ))
    })?;
    let attempt = Value::Integer(int_text(digits).map_err(Stop::refused)?);
    let document = load(jobs)?;
    let mut listed = Vec::new();
    for job in iterate(members(&document, &["jobs"])?, "the run's jobs")?.iter() {
        let name = members(job, &["name"])?;
        let conclusion = members(job, &["conclusion"])?;
        let ran = members(job, &["run_attempt"])?;
        if matches!(name, Value::Array(_) | Value::Object(_)) {
            return Err(Stop::refused(format!(
                "a job's name is a {}, which names no job",
                type_name(name)
            )));
        }
        listed.push((name.clone(), conclusion.clone(), ran.clone()));
    }
    let jobs = Jobs(listed);
    let policy = jobs.succeeded("comment-policy") && jobs.succeeded("preflight");
    let admitted = policy && jobs.succeeded_in("workspace", &attempt);
    let fis =
        policy && jobs.succeeded("workspace") && jobs.succeeded_in("fis-controller", &attempt);
    Ok(format!("{admitted} {fis}\n"))
}
