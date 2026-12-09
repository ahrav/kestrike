//! An interpreter invocation gets a fresh directory for its reply, separate from the case evidence.
//! The case shares the interpreter's process group so Rust retains the group identity through stop.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use super::super::dispatch::{ORDER, read_model};
use super::super::run::{
    CASE_SECONDS, KILL_GRACE, Runner, WORKING_INPUT_LIMIT, WORKING_LOG_LIMIT, clean_apalache,
};
use super::super::{Case, CaseFields, Depth, End, Expected, SessionModel, judge};
use super::{IMPORT, LISTING, LookupError, response, unlisted};
use crate::fixtures::close;
use crate::json::{self, Integer, Object, Value};
use crate::judge_quint::read_bounded;
use crate::process::{self, GroupStop, GroupStopped, Leader, POLL, exit_code};
use crate::quint_check as declaration;
use crate::temp_dir::make_temp_dir;
use crate::text::{Text, newlines};

const ROSTER: &str = "\
registered = frozenset(sys.argv[2:])
def declared(c):
    argv = check.command(c, 'quint', pathlib.Path('__quint_case__'), 1)
    return [c.name, c.family, c.deadline, c.expected, c.command, c.invariant, c.temporal,
            c.recipe or [], c.mutations or [], c.lasso, c.trace, c.depth, c.after,
            check.constants(c), check.replay_steps(c), argv[1:]]
json.dump({'cases': [declared(c) for c in check.cases() if c.family not in registered]}, sys.stdout)
";

pub(in crate::quint_check) struct LegacyCase {
    case: Case,
    seconds: u64,
    constants: Object,
    replay: Option<Vec<Integer>>,
    argv: Vec<String>,
}

pub(in crate::quint_check) fn roster(
    top: &Path,
    interrupt: &process::Interrupt,
    registered: &[&str],
) -> Result<Vec<LegacyCase>, LookupError> {
    let (tag, listing) = response(top, ROSTER, registered, interrupt)?;
    let cases = listed(&tag, listing).map_err(LookupError::Fault)?;
    complete_roster(&cases, registered).map_err(LookupError::Fault)?;
    Ok(cases)
}

fn complete_roster(cases: &[LegacyCase], registered: &[&str]) -> Result<(), String> {
    let present: BTreeSet<_> = cases.iter().map(|case| case.key().1).collect();
    for family in ORDER.iter().flat_map(|group| group.iter()).copied() {
        if !registered.contains(&family) && !present.contains(family) {
            return Err(format!(
                "the script's roster lacks the legacy family {family}"
            ));
        }
    }
    Ok(())
}

fn listed(tag: &str, listing: Value) -> Result<Vec<LegacyCase>, String> {
    let Value::Array(rows) = listing else {
        return Err(unlisted());
    };
    if tag != "cases" {
        return Err(unlisted());
    }
    rows.into_iter().map(declared).collect()
}

fn text(value: &Value) -> Result<&str, String> {
    match value {
        Value::String(text) => text.to_str().ok_or_else(unlisted),
        _ => Err(unlisted()),
    }
}

fn optional_text(value: &Value) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        value => text(value).map(|word| Some(word.to_owned())),
    }
}

fn optional_integer(value: &Value) -> Result<Option<Integer>, String> {
    match value {
        Value::Null => Ok(None),
        Value::Integer(number) => Ok(Some(number.clone())),
        _ => Err(unlisted()),
    }
}

fn words(values: &[Value]) -> Result<Vec<String>, String> {
    values
        .iter()
        .map(|value| text(value).map(str::to_owned))
        .collect()
}

fn declared(row: Value) -> Result<LegacyCase, String> {
    let Value::Array(row) = row else {
        return Err(unlisted());
    };
    let [
        name,
        family,
        deadline,
        expected,
        kind,
        invariant,
        temporal,
        Value::Array(recipe),
        Value::Array(mutations),
        Value::Bool(lasso),
        trace,
        depth,
        after,
        Value::Object(constants),
        replay,
        Value::Array(argv),
    ] = row.as_slice()
    else {
        return Err(unlisted());
    };
    let name = text(name)?;
    if !crate::paths::single(OsStr::new(name)) || argv.is_empty() {
        return Err(unlisted());
    }
    let mut fields = CaseFields::new(name);
    fields.family = text(family)?.into();
    fields.command = match text(kind)? {
        "typecheck" => declaration::Command::Typecheck,
        "tlc" => declaration::Command::Tlc,
        "replay" => declaration::Command::Replay,
        "simulate" => declaration::Command::Simulate,
        _ => return Err(unlisted()),
    };
    fields.expected = match text(expected)? {
        "ok" => Expected::Ok,
        "violation" => Expected::Violation,
        _ => return Err(unlisted()),
    };
    fields.invariant = optional_text(invariant)?;
    fields.temporal = optional_text(temporal)?;
    fields.recipe = words(recipe)?;
    for mutation in mutations {
        let Value::Array(pair) = mutation else {
            return Err(unlisted());
        };
        let [old, new] = pair.as_slice() else {
            return Err(unlisted());
        };
        fields
            .mutations
            .push((text(old)?.into(), text(new)?.into()));
    }
    fields.lasso = *lasso;
    fields.trace = optional_integer(trace)?;
    fields.depth = optional_integer(depth)?.map(Depth::from);
    fields.after = optional_integer(after)?;
    let deadline = optional_integer(deadline)?;
    let zero = Integer::from(0u64);
    let seconds = match deadline.as_ref() {
        Some(value) if value < &zero => 0,
        Some(value) if value > &zero => value.to_string().parse().map_err(|_| unlisted())?,
        _ => CASE_SECONDS,
    };
    fields.deadline = deadline;
    let replay = match replay {
        Value::Null => None,
        Value::Array(steps) => Some(
            steps
                .iter()
                .map(|step| optional_integer(step)?.ok_or_else(unlisted))
                .collect::<Result<_, _>>()?,
        ),
        _ => return Err(unlisted()),
    };
    Ok(LegacyCase {
        case: Case::try_from(fields).map_err(|error| error.to_string())?,
        seconds,
        constants: constants.clone(),
        replay,
        argv: words(argv)?,
    })
}

const ONE: &str = "\
import subprocess
output, quint, workers, name, reply = sys.argv[2:]
case, = (case for case in check.cases() if case.name == name)
def attached_run(argv, cwd, environment, log_file, seconds):
    reason = f'{name}: incomplete command exit 124'
    if seconds <= 0:
        raise check.Incomplete(reason)
    child = subprocess.Popen(argv, cwd=cwd, env=environment, stdout=log_file,
                             stderr=subprocess.STDOUT, start_new_session=False)
    try:
        return child.wait(timeout=seconds)
    except subprocess.TimeoutExpired:
        raise check.Incomplete(reason) from None
check.run_bounded = attached_run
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
    pub(in crate::quint_check) fn key(&self) -> (&str, &str) {
        let case = self.case.fields();
        (&case.name, &case.family)
    }

    #[cfg(test)]
    pub(in crate::quint_check) fn planted(name: &str, family: &str) -> Self {
        let mut case = CaseFields::new(name);
        case.family = family.into();
        case.command = declaration::Command::Typecheck;
        Self {
            case: Case::try_from(case).unwrap(),
            seconds: CASE_SECONDS,
            constants: Object::new(),
            replay: None,
            argv: vec!["typecheck".into(), "session.qnt".into()],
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
            .unwrap_or_else(|error| End::Failed(format!("{}: bridge: {error}", self.key().0)))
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
            .arg(self.key().0)
            .arg(reply);
        process::session(&mut command);
        crate::bounded_start::closed_above_2(&mut command);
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
            )
            .with_full_grace();
            stopped_group(&mut child, &stop)?;
            waited.map_err(|e| format!("python3 could not be watched: {e}"))?;
            return Ok(match runner.interrupt.recorded() {
                Some(signal) => End::Stopped(signal_exit(signal)),
                None => End::Incomplete(format!(
                    "{}: bridge took more than {} seconds",
                    self.key().0,
                    bound.as_secs()
                )),
            });
        }
        let stop = GroupStop::new(Duration::ZERO, None, Some(KILL_GRACE), POLL);
        let status = stopped_group(&mut child, &stop)?;
        if let Some(signal) = runner.interrupt.recorded() {
            return Ok(End::Stopped(signal_exit(signal)));
        }
        if !status.success() {
            return Err(format!("python3 ended with exit {}", exit_code(status)));
        }
        let end = self.checked_reply(reply, source, output, workers)?;
        if matches!(end, End::Incomplete(_)) {
            clean_apalache(&output.join(self.key().0))?;
        }
        Ok(end)
    }

    fn checked_reply(
        &self,
        reply: &Path,
        source: &Path,
        output: &Path,
        workers: &Integer,
    ) -> Result<End, String> {
        let end = self.read(reply)?;
        if let End::Passed(Value::Object(record)) = &end {
            self.evidence(source, output, workers, record)?;
        }
        Ok(end)
    }

    fn evidence(
        &self,
        source: &Path,
        output: &Path,
        workers: &Integer,
        record: &Object,
    ) -> Result<(), String> {
        let fields = self.case.fields();
        let directory = Path::new(&fields.name);
        let port = match (fields.command, record.get("port")) {
            (declaration::Command::Tlc, Some(Value::Integer(port))) => Some(
                port.to_string()
                    .parse::<std::num::NonZeroU16>()
                    .map_err(|_| "invalid TLC result port")?,
            ),
            (kind, Some(Value::Null)) if kind != declaration::Command::Tlc => None,
            _ => return Err("the result port differs from the declared command".into()),
        };
        let config = directory.join("tlc.json");
        let endpoint = port.map(|port| format!("127.0.0.1:{port}"));
        let expected_words = self.argv.iter().map(|word| match word.as_str() {
            "__quint_case__/tlc.json" => {
                Value::String(Text::from_os(output.join(&config).as_os_str()))
            }
            "127.0.0.1:1" if endpoint.is_some() => {
                Value::String(endpoint.as_deref().unwrap().into())
            }
            _ => Value::String(word.as_str().into()),
        });
        let Some(Value::Array(actual)) = record.get("command") else {
            return Err("the reply holds no command".into());
        };
        if !actual.iter().cloned().eq(expected_words) {
            return Err("the reply command differs from the declared command".into());
        }
        if record.get("constants") != Some(&Value::Object(self.constants.clone())) {
            return Err("the reply constants differ from the declaration".into());
        }
        let read = |path: &Path, limit| {
            read_bounded(output, path, limit, close)
                .map_err(|error| format!("{}: {error}", path.display()))
        };
        let config = read(&config, 8192)?;
        let config = std::str::from_utf8(config.bytes()).map_err(|error| error.to_string())?;
        let mut expected = Object::new();
        expected.insert("workers", Value::Integer(workers.clone()));
        if json::parse_unique(config).ok() != Some(Value::Object(expected)) {
            return Err("tlc.json differs from the requested workers".into());
        }
        let Some(Value::Object(inputs)) = record.get("inputs") else {
            return Err("the reply holds no input digests".into());
        };
        let mut left = WORKING_INPUT_LIMIT;
        for (leaf, value) in inputs.iter() {
            let name = leaf
                .to_str()
                .filter(|name| name.ends_with(".qnt") && crate::paths::single(OsStr::new(name)))
                .ok_or_else(|| "the reply names an invalid input file".to_owned())?;
            let data = read(&directory.join(name), left)?;
            if text(value)? != data.digest() {
                return Err(format!("{name}: input digest differs from the reply"));
            }
            let length = u64::try_from(data.bytes().len()).map_err(|error| error.to_string())?;
            left = left
                .checked_sub(length)
                .ok_or("the input files exceed the aggregate limit")?;
        }
        let log = read(&directory.join("quint.log"), WORKING_LOG_LIMIT)?;
        let log = newlines(String::from_utf8(log.into_bytes()).map_err(|error| error.to_string())?);
        let session_family = fields.family == "session";
        let session = if session_family
            && matches!(
                fields.command,
                declaration::Command::Replay | declaration::Command::Simulate
            ) {
            let model =
                read_model(&source.join("session.qnt")).map_err(|error| error.to_string())?;
            SessionModel::new(&model).map_err(|error| error.to_string())?
        } else {
            SessionModel::no_session()
        };
        let bound = self.constants.get("BOUND").map(text).transpose()?;
        let status = record
            .get("returncode")
            .ok_or("the reply holds no return code")?;
        let facts = judge::verdict(
            &self.case,
            &log,
            status,
            Ok(session_family),
            Ok(self.replay.clone()),
            bound,
            &session,
        )
        .map_err(|error| match error {
            super::super::Refused::Mismatch(reason)
            | super::super::Refused::Incomplete(reason)
            | super::super::Refused::Value(reason)
            | super::super::Refused::Key(reason) => reason,
        })?;
        if record.len() != 8 + facts.len()
            || !facts
                .iter()
                .all(|(key, value)| record.get_text(key) == Some(value))
        {
            return Err("the reply facts differ from the retained log".into());
        }
        Ok(())
    }

    fn read(&self, path: &Path) -> Result<End, String> {
        const MAX_REPLY: u64 = 1 << 20;
        let bad = || "invalid reply from python3".to_owned();
        let directory = path.parent().ok_or_else(bad)?;
        let output = directory.parent().ok_or_else(bad)?;
        let relative = Path::new(directory.file_name().ok_or_else(bad)?)
            .join(path.file_name().ok_or_else(bad)?);
        let read = read_bounded(output, &relative, MAX_REPLY, close)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let contents = std::str::from_utf8(read.bytes()).map_err(|_| bad())?;
        let Value::Object(value) = json::parse_unique(contents).map_err(|_| bad())? else {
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
                let code = code
                    .to_string()
                    .parse::<std::num::NonZeroU8>()
                    .map_err(|_| bad())?;
                Ok(End::Stopped(code.get()))
            }
            _ => Err(bad()),
        }
    }

    fn complete(&self, value: &Object) -> bool {
        let (Some(Value::String(expected)), Some(Value::Integer(code))) =
            (value.get("expected"), value.get("returncode"))
        else {
            return false;
        };
        let status_matches = match (
            self.case.fields().expected,
            expected.to_str(),
            code.to_string().parse::<u8>(),
        ) {
            (Expected::Ok, Some("ok"), Ok(0)) => true,
            (Expected::Violation, Some("violation"), Ok(code)) => {
                let signal = i32::from(code) - 128;
                code != 0 && code != 124 && !(1..=libc::SIGRTMAX()).contains(&signal)
            }
            _ => false,
        };
        status_matches
            && matches!(value.get("case"), Some(Value::String(name)) if name.to_str() == Some(self.key().0))
            && matches!(value.get("seconds"), Some(Value::Float(seconds)) if seconds.is_finite() && *seconds >= 0.0)
            && matches!(value.get("port"), Some(Value::Null | Value::Integer(_)))
            && matches!(value.get("command"), Some(Value::Array(argv)) if !argv.is_empty() && argv.iter().all(|word| matches!(word, Value::String(_))))
            && matches!(value.get("constants"), Some(Value::Object(_)))
            && matches!(value.get("inputs"), Some(Value::Object(inputs)) if !inputs.is_empty())
    }
}

fn stopped_group(child: &mut Child, stop: &GroupStop<'_>) -> Result<ExitStatus, String> {
    match process::stop_group(child, stop)
        .map_err(|error| format!("python3 could not be stopped: {error}"))?
    {
        GroupStopped::Reaped(status) => Ok(status),
        GroupStopped::ReapedElsewhere => Err("another waiter reaped python3".into()),
        GroupStopped::Running => Err("python3 outlived the stop".into()),
    }
}

pub(in crate::quint_check) fn signal_exit(signal: i32) -> u8 {
    u8::try_from(signal.saturating_add(128)).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::paths::tests::Scratch;
    use crate::process::Interrupt;

    #[test]
    fn a_negative_legacy_deadline_loads_and_expires_without_starting_the_command() {
        let row = json::parse_unique(r#"["probe","session",-1,"ok","typecheck",null,null,[],[],false,null,null,null,{},null,["typecheck","session.qnt"]]"#).unwrap();
        let listed = listed("cases", Value::Array(vec![row])).unwrap();
        assert_eq!(listed[0].seconds, 0);
        let scratch = Scratch::new("quint-bridge-negative-deadline");
        let out = scratch.0.join("out");
        fs::create_dir(&out).unwrap();
        fs::write(
            scratch.0.join("check.py"),
            r#"
import sys
from types import SimpleNamespace
class Incomplete(Exception): pass
def cases(): return [SimpleNamespace(name='probe')]
def run_case(case, source, output, quint, workers):
    return run_bounded(['/a-command-that-does-not-exist'], source, None, sys.stderr, -1)
"#,
        )
        .unwrap();
        let env = std::env::vars_os().collect();
        let interrupt = Interrupt::new();
        let mut progress = io::sink();
        let runner = Runner::new(&env, &interrupt, &mut progress);
        assert_eq!(
            listed[0].run(&runner, &scratch.0, &out, OsStr::new("quint"), &2u64.into()),
            End::Incomplete("probe: incomplete command exit 124".into())
        );
    }

    fn case_stamp(pid: u32) -> Option<(String, String)> {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(text) => {
                let (_, fields) = text.rsplit_once(") ").unwrap();
                let mut fields = fields.split_whitespace();
                let state = fields.next().unwrap().to_owned();
                let start = fields.nth(18).unwrap().to_owned();
                Some((state, start))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => panic!("cannot observe the case process: {error}"),
        }
    }

    #[test]
    fn a_bridged_interrupt_stops_the_case_even_if_python_does_not_forward_it() {
        let scratch = Scratch::new("quint-bridge-group");
        let out = scratch.0.join("out");
        fs::create_dir(&out).unwrap();
        fs::write(
            scratch.0.join("check.py"),
            r#"
import signal, subprocess, sys
from types import SimpleNamespace
class Incomplete(Exception): pass
def cases(): return [SimpleNamespace(name='probe')]
def run_bounded(argv, cwd, environment, log_file, seconds):
    return subprocess.Popen(argv, cwd=cwd, env=environment, stdout=log_file,
                            stderr=subprocess.STDOUT, start_new_session=True).wait()
def run_case(case, source, output, quint, workers):
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    program = '''import os, pathlib, sys, time
pathlib.Path(sys.argv[1]).write_text(f'{os.getpid()} {os.getpgrp()} {os.getppid()}\\n')
time.sleep(30)
'''
    return run_bounded([sys.executable, '-I', '-c', program, str(source / 'ready')],
                       source, None, sys.stderr, 30)
"#,
        )
        .unwrap();
        let env = std::env::vars_os().collect();
        let interrupt = Interrupt::new();
        std::thread::scope(|scope| {
            let ready = scratch.0.join("ready");
            let recorded = &interrupt;
            let stop = scope.spawn(move || {
                let until = Instant::now() + Duration::from_secs(5);
                loop {
                    if let Ok(text) = fs::read_to_string(&ready)
                        && text.ends_with('\n')
                    {
                        let ids: Vec<u32> = text
                            .split_whitespace()
                            .map(|part| part.parse().unwrap())
                            .collect();
                        let [pid, group, parent] = ids[..] else {
                            panic!("the case records its three identities");
                        };
                        let (_, stamp) = case_stamp(pid).expect("the ready case is live");
                        recorded.record(libc::SIGTERM);
                        return (pid, group, parent, stamp);
                    }
                    assert!(Instant::now() < until, "the case signals readiness");
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            let mut progress = io::sink();
            let runner = Runner::new(&env, &interrupt, &mut progress);
            let actual = LegacyCase::planted("probe", "session").run(
                &runner,
                &scratch.0,
                &out,
                OsStr::new("quint"),
                &2u64.into(),
            );
            assert_eq!(actual, End::Stopped(143));
            let (pid, group, parent, stamp) = stop.join().unwrap();
            let until = Instant::now() + Duration::from_secs(2);
            while case_stamp(pid)
                .is_some_and(|(state, same)| same == stamp && !matches!(state.as_str(), "Z" | "X"))
            {
                assert!(
                    Instant::now() < until,
                    "the interrupted case process has stopped"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                group, parent,
                "the case inherits the held interpreter's group"
            );
        });
    }

    #[test]
    fn a_bridged_stop_keeps_the_grace_after_python_exits() {
        let scratch = Scratch::new("quint-bridge-grace");
        let out = scratch.0.join("out");
        fs::create_dir(&out).unwrap();
        std::io::Write::write_all(
            &mut File::create_new(scratch.0.join("check.py")).unwrap(),
            b"import pathlib, signal, sys, time\nsignal.signal(signal.SIGTERM, lambda *args: sys.exit(0))\npathlib.Path(__file__).with_name('ready').touch()\ntime.sleep(30)\n",
        ).unwrap();
        let environ = std::env::vars_os().collect();
        let interrupt = Interrupt::new();
        std::thread::scope(|scope| {
            let stop = scope.spawn(|| {
                let marker = scratch.0.join("ready");
                let deadline = Instant::now() + Duration::from_secs(5);
                while !marker.try_exists().unwrap() {
                    assert!(Instant::now() < deadline, "Python installs its handler");
                    std::thread::sleep(Duration::from_millis(10));
                }
                let started = Instant::now();
                interrupt.record(libc::SIGTERM);
                started
            });
            let mut progress = io::sink();
            let runner = Runner::new(&environ, &interrupt, &mut progress);
            let end = LegacyCase::planted("probe", "session").run(
                &runner,
                &scratch.0,
                &out,
                OsStr::new("quint"),
                &2u64.into(),
            );
            assert_eq!(end, End::Stopped(143));
            assert!(stop.join().unwrap().elapsed() >= KILL_GRACE);
        });
    }

    #[test]
    fn a_reply_must_be_a_bounded_regular_file() {
        use crate::restart::{Start, bounded, started_again};
        const START: &str = "KESTRIKE_QUINT_REPLY_FILE";
        if let Some(directory) = started_again(START) {
            let case = LegacyCase::planted("probe", "session");
            let valid = directory.join("valid");
            let reply = directory.join("response");
            fs::write(&valid, r#"{"stopped":143}"#).unwrap();
            assert_eq!(case.read(&valid), Ok(End::Stopped(143)));
            std::os::unix::fs::symlink(&valid, &reply).unwrap();
            assert!(
                case.read(&reply)
                    .unwrap_err()
                    .contains("is a symbolic link")
            );
            fs::remove_file(&reply).unwrap();
            let cpath = std::ffi::CString::new(reply.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: cpath is a NUL-terminated path under this test's owned directory.
            assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
            assert!(
                case.read(&reply)
                    .unwrap_err()
                    .contains("is no regular file")
            );
            fs::remove_file(&reply).unwrap();
            File::create_new(&reply)
                .unwrap()
                .set_len(1_048_577)
                .unwrap();
            assert!(
                case.read(&reply)
                    .unwrap_err()
                    .contains("larger than 1048576 bytes")
            );
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args([
            "--exact",
            "--test-threads=1",
            "quint_check::bridge::bridge_case::tests::a_reply_must_be_a_bounded_regular_file",
        ]);
        let start = Start::of(&mut child, START);
        let outcome = bounded(child, Duration::from_secs(5));
        assert!(
            outcome.status.success(),
            "{}",
            String::from_utf8_lossy(&outcome.stdout)
        );
        assert!(String::from_utf8_lossy(&outcome.stdout).contains("1 passed"));
        start.expect_taken();
    }

    #[test]
    fn a_stop_reply_refuses_zero_as_its_exit_status() {
        let scratch = Scratch::new("quint-bridge-stop-reply");
        let reply = scratch.0.join("reply.json");
        File::create_new(&reply).unwrap();
        let case = LegacyCase::planted("probe", "session");
        fs::write(&reply, r#"{"stopped":143}"#).unwrap();
        assert_eq!(case.read(&reply), Ok(End::Stopped(143)));
        fs::write(&reply, r#"{"stopped":0}"#).unwrap();
        assert_eq!(case.read(&reply), Err("invalid reply from python3".into()));
    }

    #[test]
    fn a_passed_reply_status_must_match_the_declared_verdict() {
        let scratch = Scratch::new("quint-bridge-passed-reply");
        let reply = scratch.0.join("reply.json");
        File::create_new(&reply).unwrap();
        let ok = LegacyCase::planted("probe", "session");
        let mut fields = ok.case.fields().clone();
        fields.command = declaration::Command::Tlc;
        fields.invariant = Some("safety".into());
        fields.expected = Expected::Violation;
        let violation = LegacyCase {
            case: Case::try_from(fields).unwrap(),
            ..LegacyCase::planted("probe", "session")
        };
        let passed = |case: &LegacyCase, expected: &str, status: i32| {
            let response = format!(
                r#"{{"passed":{{"case":"probe","expected":"{expected}","returncode":{status},"seconds":0.0,"port":null,"command":["verify"],"constants":{{}},"inputs":{{"case.qnt":"digest"}}}}}}"#
            );
            fs::write(&reply, response).unwrap();
            case.read(&reply)
        };
        assert!(matches!(passed(&ok, "ok", 0), Ok(End::Passed(_))));
        assert!(matches!(
            passed(&violation, "violation", 1),
            Ok(End::Passed(_))
        ));
        for (case, expected, code) in [
            (&ok, "ok", 1),
            (&ok, "violation", 1),
            (&violation, "ok", 0),
            (&violation, "violation", 0),
            (&violation, "violation", 124),
            (&violation, "violation", 128 + libc::SIGHUP),
            (&violation, "violation", 128 + libc::SIGTERM),
            (&violation, "violation", -1),
            (&violation, "violation", 256),
        ] {
            assert_eq!(
                passed(case, expected, code),
                Err("invalid reply from python3".into())
            );
        }
    }

    #[test]
    fn a_passed_reply_requires_the_declared_command_and_retained_evidence() {
        let scratch = Scratch::new("quint-bridge-pass-evidence");
        let out = scratch.0.join("out");
        let directory = out.join("probe");
        fs::create_dir_all(&directory).unwrap();
        let reply = scratch.0.join("reply.json");
        File::create_new(&reply).unwrap();
        let case = LegacyCase::planted("probe", "session");
        let bytes = b"module session {}\n";
        let digest = crate::python::hexdigest(bytes);
        let passed = format!(
            r#"{{"passed":{{"case":"probe","expected":"ok","returncode":0,"seconds":0.0,"port":null,"command":["typecheck","session.qnt"],"constants":{{}},"inputs":{{"session.qnt":"{digest}"}}}}}}"#
        );
        fs::write(&reply, &passed).unwrap();
        let observe = || case.checked_reply(&reply, &scratch.0, &out, &2u64.into());
        assert!(observe().unwrap_err().starts_with("probe/tlc"));
        fs::write(directory.join("tlc.json"), r#"{"workers":2}"#).unwrap();
        fs::write(directory.join("session.qnt"), bytes).unwrap();
        assert!(observe().unwrap_err().starts_with("probe/quint.log"));
        fs::write(directory.join("quint.log"), "ERROR: typecheck failed\n").unwrap();
        assert_eq!(observe(), Err("probe: the model does not typecheck".into()));
        fs::write(directory.join("quint.log"), "").unwrap();
        assert!(matches!(observe(), Ok(End::Passed(_))));
        fs::write(directory.join("session.qnt"), b"different bytes").unwrap();
        assert_eq!(
            observe(),
            Err("session.qnt: input digest differs from the reply".into())
        );
        fs::write(directory.join("session.qnt"), bytes).unwrap();
        fs::write(
            &reply,
            passed.replace(r#""command":["typecheck""#, r#""command":["run""#),
        )
        .unwrap();
        assert_eq!(
            observe(),
            Err("the reply command differs from the declared command".into())
        );
    }

    #[test]
    fn a_roster_requires_each_legacy_family() {
        let scratch = Scratch::new("quint-roster-coverage");
        let source = scratch.0.join("quint");
        fs::create_dir(&source).unwrap();
        let families: Vec<_> = ORDER
            .iter()
            .flat_map(|group| group.iter())
            .copied()
            .filter(|family| *family != "tenure")
            .collect();
        let script = format!(
            "from types import SimpleNamespace\ndef cases():\n    return [SimpleNamespace(name=f, family=f, deadline=None, expected='ok', command='typecheck', invariant=None, temporal=None, recipe=[], mutations=[], lasso=False, trace=None, depth=None, after=None) for f in {families:?}]\ndef command(c, *args): return ['quint', 'typecheck', 'session.qnt']\ndef constants(c): return {{}}\ndef replay_steps(c): return None\n"
        );
        std::io::Write::write_all(
            &mut File::create_new(source.join("check.py")).unwrap(),
            script.as_bytes(),
        )
        .unwrap();
        let interrupt = process::Interrupt::new();
        assert_eq!(
            roster(&scratch.0, &interrupt, &["tenure"]).unwrap().len(),
            families.len()
        );
        let absent = roster(&scratch.0, &interrupt, &[]);
        assert!(
            matches!(absent, Err(LookupError::Fault(reason)) if reason == "the script's roster lacks the legacy family tenure")
        );
        fs::write(source.join("check.py"), "def cases(): return []\n").unwrap();
        let empty = roster(&scratch.0, &interrupt, &["tenure"]);
        assert!(
            matches!(empty, Err(LookupError::Fault(reason)) if reason == format!("the script's roster lacks the legacy family {}", ORDER[0][0]))
        );
    }

    #[test]
    fn the_per_case_start_reports_exec_format_for_an_invalid_python_executable() {
        let scratch = Scratch::new("quint-bridge-format");
        let python = scratch.0.join("python3");
        let marker = scratch.0.join("shell-ran");
        let quoted = crate::shell::join([&Text::from_os(marker.as_os_str())]);
        fs::write(&python, format!(": > {quoted}\n")).unwrap();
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
        assert!(!marker.try_exists().unwrap());
    }
}
