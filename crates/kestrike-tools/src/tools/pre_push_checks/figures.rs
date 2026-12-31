//! Changes to `docs/` in the push range trigger the scan. When the tip shares a merge base with
//! `origin/main`, the scan also covers documentation changes since that fork, including changes from
//! earlier pushes.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;

use crate::environ::Environ;
use crate::git;
use crate::hook::{Failure, Plan, argument, short};
use crate::text::Text;
use crate::tools::scan_document_figures::{NAME, scan_range};

use super::{Exit, cancel, say};

const MAIN: &str = "refs/remotes/origin/main";

fn changes_pages(environ: &Environ, base: &Text, tip: &Text) -> Result<bool, Failure> {
    let args: [OsString; 10] = [
        "diff".into(),
        "--no-renames".into(),
        "--no-relative".into(),
        "--ignore-submodules=none".into(),
        "--name-only".into(),
        "-z".into(),
        argument(base),
        argument(tip),
        "--".into(),
        ":(top)docs".into(),
    ];
    Ok(!git::git(environ, &args)?.is_empty())
}

fn main_fork(environ: &Environ, tip: &Text) -> Result<Option<Text>, Failure> {
    let args = ["rev-parse", "--verify", "--quiet", "--end-of-options", MAIN];
    let read = git::output(environ, &args)?;
    if read.status.code() == Some(1) && read.stdout.is_empty() {
        return Ok(None);
    }
    if !read.status.success() {
        return Err(git::failed(&args, &read.stderr).into());
    }
    let fork = git::merge_base(environ, OsString::from(MAIN), argument(tip))?;
    Ok(fork.as_deref().map(Text::from))
}

fn ranged(environ: &Environ, base: &Text, tip: &Text) -> Result<Option<Text>, Failure> {
    if !changes_pages(environ, base, tip)? {
        return Ok(None);
    }
    cancel::check().map_err(Failure::Cancelled)?;
    Ok(Some(
        main_fork(environ, tip)?.unwrap_or_else(|| base.clone()),
    ))
}

pub(super) fn failures(plan: &Plan) -> Result<Vec<String>, Exit> {
    let environ = plan.environ();
    let mut failures = Vec::new();
    let mut judged: Vec<(Text, &Text)> = Vec::new();
    for (base, tip) in plan.scans() {
        let ranged = ranged(environ, base, tip);
        cancel::check()?;
        let Some(base) = ranged.map_err(|failure| super::refused(&failure))? else {
            continue;
        };
        let pair = (base, tip);
        if judged.contains(&pair) {
            continue;
        }
        let said = say(&format!(
            "pre-push: {}: tool.sh {NAME} --base {}",
            short(tip),
            short(&pair.0)
        ));
        cancel::check()?;
        said?;
        let code = scan_range(
            environ,
            &argument(&pair.0),
            &argument(tip),
            io::stderr().as_fd(),
        );
        cancel::check()?;
        if code != 0 {
            failures.push(format!(
                "scripts/tool.sh {NAME} --base {} --head {tip}",
                pair.0
            ));
        }
        judged.push(pair);
    }
    Ok(failures)
}
