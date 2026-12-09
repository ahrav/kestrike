//! An interpreter invocation gets a fresh directory for its reply, separate from the case evidence.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::super::End;
use super::super::run::{CASE_SECONDS, KILL_GRACE, Runner};
use super::{IMPORT, LISTING, LookupError, response, unlisted};
use crate::json::{self, Integer, Object, Value};
use crate::process::{self, GroupStop, Leader, POLL, exit_code};
use crate::temp_dir::make_temp_dir;

const ROSTER: &str = "\
json.dump({'cases': [[c.name, c.family, c.deadline] for c in check.cases()]}, sys.stdout)
";

pub(in crate::quint_check) struct LegacyCase {
    pub(in crate::quint_check) name: String,
    pub(in crate::quint_check) family: String,
    seconds: u64,
}

pub(in crate::quint_check) fn roster(
    top: &Path,
    interrupt: &process::Interrupt,
) -> Result<Vec<LegacyCase>, LookupError> {
    let (tag, listing) = response(top, ROSTER, &[], interrupt)?;
    listed(&tag, listing).map_err(LookupError::Fault)
}

fn listed(tag: &str, listing: Value) -> Result<Vec<LegacyCase>, String> {
    let Value::Array(rows) = listing else {
        return Err(unlisted());
    };
    if tag != "cases" {
        return Err(unlisted());
    }
    rows.into_iter()
        .map(|row| {
            let Value::Array(row) = row else {
                return Err(unlisted());
            };
            let [Value::String(name), Value::String(family), deadline] = row.as_slice() else {
                return Err(unlisted());
            };
            let name = name
                .to_str()
                .filter(|name| crate::paths::single(OsStr::new(name)))
                .ok_or_else(unlisted)?;
            let family = family.to_str().ok_or_else(unlisted)?;
            let seconds = match deadline {
                Value::Null => CASE_SECONDS,
                Value::Integer(n) => match n.to_string().parse::<u64>().map_err(|_| unlisted())? {
                    0 => CASE_SECONDS,
                    seconds => seconds,
                },
                _ => return Err(unlisted()),
            };
            Ok(LegacyCase {
                name: name.into(),
                family: family.into(),
                seconds,
            })
        })
        .collect()
}

const ONE: &str = "\
output, quint, workers, name, reply = sys.argv[2:]
case, = (case for case in check.cases() if case.name == name)
try:
    result = {'passed': check.run_case(case, source, pathlib.Path(output), quint, int(workers))}
except check.Incomplete as error:
    result = {'incomplete': str(error)}
except SystemExit as error:
    result = {'stopped': error.code}
except Exception as error:
    result = {'failed': str(error)}
with open(reply, 'x', encoding='utf-8') as file:
    json.dump(result, file)
";

impl LegacyCase {
    #[cfg(test)]
    pub(in crate::quint_check) fn planted(name: &str, family: &str) -> Self {
        Self {
            name: name.into(),
            family: family.into(),
            seconds: CASE_SECONDS,
        }
    }

    pub(in crate::quint_check) fn run(
        &self,
        runner: &Runner<'_>,
        source: &Path,
        output: &Path,
        quint: &OsStr,
        workers: &Integer,
    ) -> End {
        if let Some(signal) = runner.interrupt.recorded() {
            return End::Stopped(signal_exit(signal));
        }
        self.started(runner, source, output, quint, workers)
            .unwrap_or_else(|error| End::Failed(format!("{}: bridge: {error}", self.name)))
    }

    fn started(
        &self,
        runner: &Runner<'_>,
        source: &Path,
        output: &Path,
        quint: &OsStr,
        workers: &Integer,
    ) -> Result<End, String> {
        let private = make_temp_dir(".quint-bridge-", output).map_err(|e| e.to_string())?;
        let reply = private.join("response.json");
        let end = self.exchange(runner, source, output, quint, workers, &reply);
        let cleared = fs::remove_dir_all(&private);
        let end = end?;
        cleared.map_err(|e| format!("{}: {e}", private.display()))?;
        Ok(end)
    }
    fn exchange(
        &self,
        runner: &Runner<'_>,
        source: &Path,
        output: &Path,
        quint: &OsStr,
        workers: &Integer,
        reply: &Path,
    ) -> Result<End, String> {
        let bound = Duration::from_secs(self.seconds).saturating_add(LISTING);
        let cutoff = Instant::now()
            .checked_add(bound)
            .ok_or_else(|| "deadline is too large".to_owned())?;
        let failed = |e: io::Error| format!("python3 cannot be started: {e}");
        crate::environ::check(runner.environ).map_err(failed)?;
        let mut command = Command::new("python3");
        command.env_clear();
        crate::environ::give(&mut command, runner.environ);
        command
            .args(["-I", "-B", "-c", &format!("{IMPORT}{ONE}")])
            .arg(source.join("check.py"))
            .arg(output)
            .arg(quint)
            .arg(workers.to_string())
            .arg(&self.name)
            .arg(reply);
        process::session(&mut command);
        process::exec_last(&mut command, process::Environment::Cleared).map_err(failed)?;
        let mut child = command.spawn().map_err(failed)?;
        let waited = process::leader_left_by(child.id(), Some(cutoff), POLL, &|| {
            runner.interrupt.recorded().is_some()
        });
        if !matches!(waited, Ok(Leader::Exited)) {
            let stop = GroupStop::new(
                KILL_GRACE + Duration::from_secs(2),
                None,
                Some(KILL_GRACE),
                POLL,
            );
            process::stop_group(&mut child, &stop)
                .map_err(|e| format!("python3 could not be stopped: {e}"))?;
            waited.map_err(|e| format!("python3 could not be watched: {e}"))?;
            return Ok(match runner.interrupt.recorded() {
                Some(signal) => End::Stopped(signal_exit(signal)),
                None => End::Incomplete(format!(
                    "{}: bridge took more than {} seconds",
                    self.name,
                    bound.as_secs()
                )),
            });
        }
        let status = child
            .wait()
            .map_err(|e| format!("python3 could not be reaped: {e}"))?;
        if !status.success() {
            if let Some(signal) = runner.interrupt.recorded() {
                return Ok(End::Stopped(signal_exit(signal)));
            }
            return Err(format!("python3 ended with exit {}", exit_code(status)));
        }
        self.read(reply)
    }

    fn read(&self, path: &Path) -> Result<End, String> {
        const MAX_REPLY: u64 = 1 << 20;
        let failed = |e: io::Error| format!("{}: {e}", path.display());
        let mut contents = String::new();
        File::open(path)
            .map_err(failed)?
            .take(MAX_REPLY + 1)
            .read_to_string(&mut contents)
            .map_err(failed)?;
        if contents.len() as u64 > MAX_REPLY {
            return Err("response is too large".into());
        }
        let bad = || "invalid reply from python3".to_owned();
        let Value::Object(value) = json::parse_unique(&contents).map_err(|_| bad())? else {
            return Err(bad());
        };
        let mut members = value.into_members();
        match (members.next(), members.next()) {
            (Some((key, Value::Object(value))), None)
                if key == "passed" && self.complete(&value) =>
            {
                Ok(End::Passed(Value::Object(value)))
            }
            (Some((key, Value::String(reason))), None) if key == "incomplete" => {
                Ok(End::Incomplete(reason.to_str().ok_or_else(bad)?.to_owned()))
            }
            (Some((key, Value::String(reason))), None) if key == "failed" => {
                Ok(End::Failed(reason.to_str().ok_or_else(bad)?.to_owned()))
            }
            (Some((key, Value::Integer(code))), None) if key == "stopped" => {
                Ok(End::Stopped(code.to_string().parse().map_err(|_| bad())?))
            }
            _ => Err(bad()),
        }
    }

    fn complete(&self, value: &Object) -> bool {
        matches!(value.get("case"), Some(Value::String(name)) if name.to_str() == Some(self.name.as_str()))
            && matches!(value.get("expected"), Some(Value::String(expected)) if matches!(expected.to_str(), Some("ok" | "violation")))
            && matches!(value.get("returncode"), Some(Value::Integer(_)))
            && matches!(value.get("seconds"), Some(Value::Float(seconds)) if seconds.is_finite() && *seconds >= 0.0)
            && matches!(value.get("port"), Some(Value::Null | Value::Integer(_)))
            && matches!(value.get("command"), Some(Value::Array(argv)) if !argv.is_empty() && argv.iter().all(|word| matches!(word, Value::String(_))))
            && matches!(value.get("constants"), Some(Value::Object(_)))
            && matches!(value.get("inputs"), Some(Value::Object(inputs)) if !inputs.is_empty())
    }
}

pub(in crate::quint_check) fn signal_exit(signal: i32) -> u8 {
    u8::try_from(signal.saturating_add(128)).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::paths::tests::Scratch;
    use crate::process::Interrupt;

    #[test]
    fn the_per_case_start_reports_exec_format_for_an_invalid_python_executable() {
        let scratch = Scratch::new("quint-bridge-format");
        let python = scratch.0.join("python3");
        fs::write(&python, "not an executable\n").unwrap();
        fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
        let out = scratch.0.join("out");
        fs::create_dir(&out).unwrap();
        let environ = vec![("PATH".into(), scratch.0.clone().into_os_string())];
        let interrupt = Interrupt::new();
        let mut progress = io::sink();
        let runner = Runner::new(&environ, &interrupt, &mut progress);
        let end = LegacyCase::planted("probe", "session").run(
            &runner,
            &scratch.0,
            &out,
            OsStr::new("quint"),
            &2u64.into(),
        );
        assert!(
            matches!(end, End::Failed(ref reason) if reason.contains("Exec format error")),
            "{end:?}"
        );
        assert!(fs::read_dir(out).unwrap().next().is_none());
    }
}
