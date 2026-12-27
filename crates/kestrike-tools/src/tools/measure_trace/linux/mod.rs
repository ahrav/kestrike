//! A source-tree digest mismatch takes precedence over an error from `trace::run`.

use std::ffi::OsString;
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

mod evidence;
#[cfg(test)]
mod tests;
mod trace;

use super::NAME;

const MEASURE: &str = "measure";
const USAGE: &str = "usage: measure-trace CHECKOUT BINARY NEW_EVIDENCE_DIR SECONDS, BINARY the built \
                     kestrike-measure; on the measurement road this tool stands behind \
                     kestrike-measure and ahead of measure-judge: docs/agents/tools.md, section \
                     The measurement road.";
type Fault = Box<dyn std::error::Error>;

struct Run {
    checkout: PathBuf,
    top: PathBuf,
    exe: PathBuf,
    tools: PathBuf,
    out: PathBuf,
    seconds: u64,
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    match Run::parse(args).and_then(Run::check) {
        Ok(()) => {
            println!("measure trace passed");
            0
        }
        Err(error) => {
            eprintln!("{NAME}: {error}");
            1
        }
    }
}

fn directory(path: &Path) -> Result<PathBuf, Fault> {
    let canonical = path.canonicalize()?;
    if canonical.is_dir() {
        Ok(canonical)
    } else {
        Err(format!("{path:?} is not a directory").into())
    }
}

fn env_path(name: &str) -> Result<PathBuf, Fault> {
    let path = std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    path.ok_or_else(|| format!("{name} must name an absolute path").into())
}

impl Run {
    fn parse(args: &[OsString]) -> Result<Self, Fault> {
        let [checkout, exe, out, seconds] = args else {
            return Err(USAGE.into());
        };
        let seconds = seconds
            .to_str()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| (1..=604_800).contains(n))
            .ok_or("SECONDS must be in 1..=604800")?;
        let checkout = directory(Path::new(checkout))?;
        let top = directory(&env_path("KESTRIKE_CELL_TOP")?)?;
        let exe = Path::new(exe).canonicalize()?;
        let tools = env_path("KESTRIKE_CELL_TOOLS")?.canonicalize()?;
        let requested = Path::new(out);
        let parent = directory(
            requested
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        let name = requested
            .file_name()
            .ok_or("evidence path has no final component")?;
        let out = parent.join(name);
        if out.starts_with(&checkout) || out.starts_with(&top) {
            return Err("evidence directory must stand outside both source trees".into());
        }
        DirBuilder::new().mode(0o700).create(&out)?;
        println!("{}", out.display());
        Ok(Self {
            checkout,
            top,
            exe,
            tools,
            out,
            seconds,
        })
    }

    fn check(self) -> Result<(), Fault> {
        let identity = evidence::Identity::read(&self, std::env::vars_os())?;
        let before = evidence::trees(&self)?;
        evidence::write(&self.out.join("before.sha256"), before.join("\n") + "\n")?;
        let result = trace::run(&self);
        let after = evidence::trees(&self)?;
        evidence::write(&self.out.join("after.sha256"), after.join("\n") + "\n")?;
        if before != after {
            return Err("a source tree changed".into());
        }
        let stops = result?;
        evidence::record(&evidence::text(&self.out.join("stdout"))?, &identity)?;
        trace::judge(&self.out, &stops)
    }
}
