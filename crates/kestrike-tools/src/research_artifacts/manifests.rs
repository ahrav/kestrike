//! [`read`] parses one manifest and returns its bench targets, its benchmark harness crates and
//! whether it holds a `[package]` table where `autobenches` is absent or has a value other than the
//! boolean `false`.

use std::io;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

/// The benchmark harness crates, as crates.io names them, with `_` read as `-`.
const BENCH_CRATES: [&str; 19] = [
    "bencher",
    "benchmarking",
    "brunch",
    "codspeed",
    "codspeed-bencher-compat",
    "codspeed-criterion-compat",
    "codspeed-divan-compat",
    "criterion",
    "criterion-cycles-per-byte",
    "criterion-perf-events",
    "criterion2",
    "divan",
    "easybench",
    "glassbench",
    "gungraun",
    "iai",
    "iai-callgrind",
    "microbench",
    "tango-bench",
];

const DEPENDENCY_TABLES: [&str; 5] = [
    "dependencies",
    "dev-dependencies",
    "dev_dependencies",
    "build-dependencies",
    "build_dependencies",
];

/// The stack of each thread [`on_stack`] starts. The TOML parser takes 80 levels of nesting, and a
/// dotted key of 80 parts at each of 80 nested inline tables builds a tree some 6,400 tables deep,
/// whose drop descends one call for each table.
const STACK: usize = 64 << 20;

pub struct Manifest {
    /// One pair for each bench target, in the order the manifest declares them: the target's `name`
    /// and its `path`, each where it is a string.
    pub targets: Vec<(Option<String>, Option<String>)>,
    /// Each benchmark harness crate with the dependency table that names it, as `workspace.` or
    /// `target.<platform>.` and the table's key.
    pub crates: Vec<(String, String)>,
    /// `finds` is `true` where `[package]` is a table and its `autobenches` is absent or a value other
    /// than the boolean `false`.
    pub finds: bool,
}

/// `read` folds each `\r\n` of `text` into `\n` and parses it as TOML through [`on_stack`]. The inner
/// result is the manifest, or the parser's message for text that is no TOML document; a carriage
/// return that stands in the text after the fold gives a message of its own before `read` starts the
/// parser thread.
///
/// # Errors
///
/// `read` returns the error of a thread that does not start.
pub fn read(text: &str) -> io::Result<Result<Manifest, String>> {
    let text = text.replace("\r\n", "\n");
    if text.contains('\r') {
        return Ok(Err(
            "a carriage return stands outside a line break".to_owned()
        ));
    }
    on_stack(|| parsed(&text))
}

/// `on_stack` runs `work` on a scoped thread with a stack of [`STACK`] bytes and joins it before it
/// returns, so `work` builds and drops its values on that thread's stack; a panic of the thread
/// resumes in the caller.
///
/// # Errors
///
/// `on_stack` returns the error of a thread that does not start.
pub fn on_stack<T: Send>(work: impl FnOnce() -> T + Send) -> io::Result<T> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, work)?;
        Ok(worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    })
}

/// `parsed` returns the plain data of [`Manifest`], so the parsed tree is dropped on the thread that
/// built it.
fn parsed(text: &str) -> Result<Manifest, String> {
    let document = DeTable::parse(text).map_err(|error| error.message().to_owned())?;
    let tables = document.get_ref();
    let finds = match member(tables, "package") {
        Some(DeValue::Table(package)) => !matches!(
            member(package, "autobenches"),
            Some(DeValue::Boolean(false))
        ),
        _ => false,
    };
    Ok(Manifest {
        targets: bench_targets(tables),
        crates: bench_crates(tables),
        finds,
    })
}

fn member<'a, 'i>(table: &'a DeTable<'i>, key: &str) -> Option<&'a DeValue<'i>> {
    table.get(key).map(Spanned::get_ref)
}

/// `bench_targets` reads the top-level `bench` key: each item of an array is one target, and a value
/// of any other type is one target. A field that is no string, or of a target that is no table, is
/// `None`.
fn bench_targets(tables: &DeTable<'_>) -> Vec<(Option<String>, Option<String>)> {
    let declared: Vec<&DeValue<'_>> = match member(tables, "bench") {
        None => Vec::new(),
        Some(DeValue::Array(items)) => items.into_iter().map(Spanned::get_ref).collect(),
        Some(other) => vec![other],
    };
    let field = |target: &DeValue<'_>, key| match target {
        DeValue::Table(table) => match member(table, key) {
            Some(DeValue::String(value)) => Some(value.to_string()),
            _ => None,
        },
        _ => None,
    };
    declared
        .into_iter()
        .map(|target| (field(target, "name"), field(target, "path")))
        .collect()
}

/// `bench_crates` reads the dependency tables of the package, of a `workspace` table and of each
/// table under a `target` table. A dependency's crate is its `package` key where that is a string,
/// else its own key, and it is a harness crate where its lowercase form with `_` read as `-` is one
/// of [`BENCH_CRATES`].
fn bench_crates(tables: &DeTable<'_>) -> Vec<(String, String)> {
    let mut owners = vec![(String::new(), tables)];
    if let Some(DeValue::Table(workspace)) = member(tables, "workspace") {
        owners.push(("workspace.".to_owned(), workspace));
    }
    if let Some(DeValue::Table(targets)) = member(tables, "target") {
        for (name, table) in targets.iter() {
            if let DeValue::Table(table) = table.get_ref() {
                owners.push((format!("target.{}.", name.get_ref()), table));
            }
        }
    }
    let mut found = Vec::new();
    for (prefix, owner) in owners {
        for key in DEPENDENCY_TABLES {
            let Some(DeValue::Table(dependencies)) = member(owner, key) else {
                continue;
            };
            for (name, spec) in dependencies.iter() {
                let package = match spec.get_ref() {
                    DeValue::Table(spec) => member(spec, "package"),
                    _ => None,
                };
                let name = match package {
                    Some(DeValue::String(package)) => package.as_ref(),
                    _ => name.get_ref().as_ref(),
                };
                if BENCH_CRATES.contains(&name.to_lowercase().replace('_', "-").as_str()) {
                    found.push((name.to_owned(), format!("{prefix}{key}")));
                }
            }
        }
    }
    found
}
