use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use super::args::{PooledOptions, parse_pooled};
use super::write::{self, Model, Rewrite, Trace, at, close};
use crate::args::Parsed;
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::stream::{catch_file_size_signal, emit};

#[derive(Clone, Copy)]
pub enum OutputPolicy {
    Existing,
    Empty,
    EmptyResolved,
}

#[derive(Clone, Copy)]
pub enum PoolStyle {
    Standard,
    Tenure,
}

pub struct Pooled<'a> {
    pub model: &'a Model,
    pub output: OutputPolicy,
    pub style: PoolStyle,
}

pub fn write_pooled(
    pool: &Pooled<'_>,
    top: &Path,
    args: &[OsString],
    build: impl FnOnce() -> Result<Vec<Trace>, String>,
    rewrite: Rewrite,
) -> u8 {
    let model = pool.model;
    let opts = match parse_pooled(model.tool, model.about, args, model.limit) {
        Parsed::Run(opts) => opts,
        Parsed::Refused { code, text } => return write::report(&text, code),
        Parsed::Help(text) => {
            return match catch_file_size_signal().and_then(|()| emit(io::stdout().as_fd(), &text)) {
                Ok(()) => 0,
                Err(error) => write::fail(model, &format!("standard output: {error}"), 120),
            };
        }
    };
    match generate(pool, top, &opts, build, rewrite) {
        Ok(()) => 0,
        Err(error) => write::fail(model, &error, 1),
    }
}

fn empty(path: &Path, resolved: bool) -> Result<(), String> {
    match fs::read_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(at(path)(error)),
        Ok(mut entries) => match entries.next().transpose().map_err(at(path))? {
            None => Ok(()),
            Some(_) if resolved => Err(at(path)("the output directory holds entries")),
            Some(_) => Err("the output directory holds entries".into()),
        },
    }
}

fn output(policy: OutputPolicy, path: &Path) -> Result<PathBuf, String> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    if matches!(policy, OutputPolicy::Empty) {
        empty(path, false)?;
    }
    let at = paths::resolve(path).map_err(|error| format!("--output: {error}"))?;
    if matches!(policy, OutputPolicy::EmptyResolved) {
        empty(&at, true)?;
    }
    Ok(at)
}

fn executable(quint: &OsStr, path: Option<&OsStr>) -> Result<PathBuf, String> {
    if quint.as_bytes().contains(&b'/') {
        return paths::resolve(Path::new(quint)).map_err(at(Path::new(quint)));
    }
    let path = path.unwrap_or_else(|| OsStr::new("/bin:/usr/bin"));
    let found = (!path.is_empty())
        .then(|| {
            std::env::split_paths(path)
                .map(|entry| entry.join(quint))
                .find(|p| paths::executable(p))
        })
        .flatten();
    let found = found.ok_or_else(|| {
        format!(
            "{}: no executable of that name on PATH",
            Path::new(quint).display()
        )
    })?;
    absolute(&found)
}
fn absolute(found: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(found).map_err(at(found))?;
    let bytes = absolute.as_os_str().as_bytes();
    let root = if bytes.starts_with(b"//") && !bytes.starts_with(b"///") {
        b"//".as_slice()
    } else {
        b"/"
    };
    let mut parts = Vec::new();
    for part in bytes.split(|&byte| byte == b'/') {
        match part {
            b"" | b"." => (),
            b".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    Ok(PathBuf::from(OsString::from_vec(
        [root, &parts.join(&b'/')].concat(),
    )))
}

fn generate(
    pool: &Pooled<'_>,
    top: &Path,
    options: &PooledOptions,
    build: impl FnOnce() -> Result<Vec<Trace>, String>,
    rewrite: Rewrite,
) -> Result<(), String> {
    let out = output(pool.output, Path::new(&options.paths.output))?;
    let quint = executable(&options.paths.quint, std::env::var_os("PATH").as_deref())?;
    let traces = build()?;
    if traces.is_empty() {
        return Err("the writer declares no traces".into());
    }
    let mut names = BTreeSet::new();
    for trace in &traces {
        if !names.insert(trace.name()) {
            return Err(format!("{}: declared twice", trace.name()));
        }
        let destination = out.join(leaf(trace));
        match destination.symlink_metadata() {
            Ok(status) if status.is_dir() => {
                return Err(at(&destination)("the trace destination is a directory"));
            }
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(at(&destination)(error)),
        }
    }
    let source = write::model_path(top, pool.model);
    let bytes = write::read_model(&source, close)?;
    let text = std::str::from_utf8(&bytes).map_err(at(&source))?;
    let job = Job {
        pool,
        out: &out,
        quint: &quint,
        limit: options.limit,
        text,
        digest: crate::python::hexdigest(&bytes),
        rewrite,
    };
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&out)
        .map_err(at(&out))?;
    let staged = scheduled(&traces, options.jobs, |trace| job.one(trace))?;
    publish(&out, &traces, staged)
}

fn scheduled<T: Send>(
    traces: &[Trace],
    jobs: usize,
    one: impl Fn(&Trace) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    let queue = Mutex::new((
        traces.iter().enumerate(),
        Vec::with_capacity(traces.len()),
        false,
    ));
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..jobs.min(traces.len()) {
            match thread::Builder::new().spawn_scoped(scope, || {
                loop {
                    let next = {
                        let mut work = queue.lock().expect("queue operations do not panic");
                        if work.2 {
                            return;
                        }
                        work.0.next()
                    };
                    let Some((at, trace)) = next else { return };
                    let result = one(trace);
                    let mut work = queue.lock().expect("queue operations do not panic");
                    work.2 |= result.is_err();
                    work.1.push((at, result));
                }
            }) {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    queue.lock().expect("queue operations do not panic").2 = true;
                    return Err(format!("a Quint worker did not start: {error}"));
                }
            }
        }
        let mut panicked = false;
        for handle in handles {
            panicked |= handle.join().is_err();
        }
        if panicked {
            Err("a Quint worker panicked".to_owned())
        } else {
            Ok(())
        }
    })?;
    let (_, mut done, _) = queue.into_inner().expect("queue operations do not panic");
    done.sort_unstable_by_key(|(at, _)| *at);
    let written = done
        .into_iter()
        .map(|(_, result)| result)
        .collect::<Result<Vec<_>, _>>()?;
    if written.len() != traces.len() {
        return Err("the pool did not run every trace".into());
    }
    Ok(written)
}

fn leaf(trace: &Trace) -> String {
    format!("{}.itf.json", trace.name())
}
struct Job<'a> {
    pool: &'a Pooled<'a>,
    out: &'a Path,
    quint: &'a Path,
    limit: Option<Duration>,
    text: &'a str,
    digest: String,
    rewrite: Rewrite,
}

struct Staged {
    states: String,
    path: PathBuf,
}

impl Job<'_> {
    fn one(&self, trace: &Trace) -> Result<Staged, String> {
        let model = self.pool.model;
        let directory = self.out.join(trace.name());
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .map_err(at(&directory))?;
        write::write_inputs(model, trace, &directory, self.text, close)?;
        let (main, init) = match self.pool.style {
            PoolStyle::Standard => (None, None),
            PoolStyle::Tenure => (Some("coreCase"), Some("caseInit")),
        };
        let raw = Path::new("quint.itf.json");
        let argv = write::arguments_for(model, trace, raw, main, init);
        super::quint::run_with_limit(
            self.quint.as_os_str(),
            &argv,
            &directory,
            Stdio::null,
            self.limit,
        )
        .map_err(|error| format!("{}: {error}", trace.name()))?;
        let (mut data, format, mode) = read_trace(&directory.join(raw))
            .map_err(|error| format!("{}: Quint wrote no readable trace: {error}", trace.name()))?;
        let Some(Value::Array(states)) = data.get("states") else {
            unreachable!("read_trace checked the states")
        };
        write::check_length(trace, states.len())?;
        let states = json::line_sorted(data.get("states").expect("read_trace checked the states"));
        (self.rewrite)(&mut data, trace).map_err(|error| format!("{}: {error}", trace.name()))?;
        let mut meta = Object::new();
        meta.insert("format", format);
        meta.insert(
            model.name,
            Value::Object(record(self.pool.style, &self.digest, trace)),
        );
        data.insert("#meta", Value::Object(meta));
        let path = directory.join(format!("{}.new", leaf(trace)));
        write::stage(&path, mode, &json::dump(&Value::Object(data)))?;
        Ok(Staged { states, path })
    }
}

fn read_trace(path: &Path) -> Result<(Object, Value, u32), String> {
    const LIMIT: u64 = 64 << 20;
    let mut opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(path)
        .map_err(|error| error.to_string())?;
    let read = (|| {
        let status = opened.metadata().map_err(|error| error.to_string())?;
        if !status.is_file() {
            return Err("the trace is no regular file".into());
        }
        let mut text = String::new();
        (&mut opened)
            .take(LIMIT + 1)
            .read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        if text.len() as u64 > LIMIT {
            return Err(format!("the trace exceeds {LIMIT} bytes"));
        }
        Ok((text, status.permissions().mode() & 0o777))
    })();
    let closed = close(opened).map_err(|error| error.to_string());
    let (text, mode) = read.and_then(|read| closed.map(|()| read))?;
    let Value::Object(data) = json::parse_unique(&text).map_err(|error| error.to_string())? else {
        return Err("the trace is not an object".into());
    };
    let format = match data.get("#meta") {
        Some(Value::Object(meta)) => meta.get("format"),
        _ => None,
    };
    let Some(format @ Value::String(_)) = format else {
        return Err("the ITF format is not a string".into());
    };
    if !matches!(data.get("states"), Some(Value::Array(states)) if states.iter().all(|state| matches!(state, Value::Object(_))))
    {
        return Err("the states are not a list of objects".into());
    }
    let format = format.clone();
    Ok((data, format, mode))
}
fn record(style: PoolStyle, digest: &str, trace: &Trace) -> Object {
    let mut record = Object::new();
    record.insert("model_sha256", Value::String(digest.into()));
    for (key, value) in &trace.meta {
        record.insert(*key, value.clone());
    }
    record.insert("seed", Value::String(format!("{:#x}", trace.seed).into()));
    let steps = Value::Integer(Integer::from(trace.steps));
    if matches!(style, PoolStyle::Standard) {
        record.insert("steps", steps.clone());
    }
    if let Some(recipe) = trace.recipe() {
        record.insert("recipe", write::actions(recipe));
    }
    if matches!(style, PoolStyle::Tenure) {
        record.insert("steps", steps);
    }
    record
}

fn publish(output: &Path, traces: &[Trace], staged: Vec<Staged>) -> Result<(), String> {
    let mut seen = BTreeMap::new();
    for (trace, job) in traces.iter().zip(&staged) {
        if let Some(earlier) = seen.insert(&job.states, trace.name()) {
            return Err(format!(
                "{}: its states equal those of {earlier}",
                trace.name()
            ));
        }
    }
    for (at, (trace, job)) in traces.iter().zip(staged).enumerate() {
        let path = output.join(leaf(trace));
        fs::rename(job.path, &path).map_err(|error| {
            format!("{}: publishing after {at} traces: {error}", path.display())
        })?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "pooled_tests.rs"]
mod tests;
