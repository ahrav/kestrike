use super::exit::{Exit, Refusal, Rerun};
use crate::failover::report::Ended;
use crate::failover::restart::Check;
use crate::failover::retire::Target;
use crate::storage::store_tests::record;

/// Every kind of rerun, kept by hand: a new kind enters the list by its author's hand. The case below and the
/// gated owner's case of a rerun's code walk it.
pub(crate) const RERUNS: [Rerun; 15] = [
    Rerun::ControllerEvent,
    Rerun::Metadata,
    Rerun::PortClosed,
    Rerun::RecordedHolder,
    Rerun::Poisoned,
    Rerun::Unwound,
    Rerun::Takeover,
    Rerun::RoleChanged,
    Rerun::RoleUnsettled,
    Rerun::Records,
    Rerun::Unactivated,
    Rerun::Withdrawn,
    Rerun::Planned,
    Rerun::TimeNamespace,
    Rerun::Cleared,
];

/// HOST-LOSS-KEEPS-VOLUME: a retirement request, a refusal and a retired volume park the process, so its supervisor
/// starts no new incarnation over them; every other kind, a rerun of any cause included, ends the process. The match
/// stops compiling when `Exit` gains a kind; the table checks that kind once a row names it.
#[test]
fn each_exit_kind_either_parks_or_ends_the_process() {
    let target = Target::of(&record());
    let table = [
        (Exit::Stopped, false),
        (Exit::Rerun(Rerun::ControllerEvent), false),
        (Exit::Held { recovery: target }, false),
        (Exit::Deposed, false),
        (Exit::Retire(target), true),
        (Exit::Refused(Refusal::Restart(Check::SuffixOnly)), true),
        (Exit::Retired, true),
        (Exit::Fault("unreadable configuration".to_owned()), false),
    ];
    for (exit, parks) in &table {
        match exit {
            Exit::Stopped
            | Exit::Rerun(_)
            | Exit::Held { .. }
            | Exit::Deposed
            | Exit::Retire(_)
            | Exit::Refused(_)
            | Exit::Retired
            | Exit::Fault(_) => {}
        }
        assert_eq!(exit.parks(), *parks, "{exit:?}");
    }
    for cause in RERUNS {
        assert!(!Exit::Rerun(cause).parks(), "{cause:?}");
    }
}

#[test]
fn each_kind_of_rerun_reports_its_label() {
    for cause in RERUNS {
        let label = match cause {
            Rerun::RoleChanged => Ended::RoleChanged,
            Rerun::Takeover => Ended::Takeover,
            Rerun::ControllerEvent
            | Rerun::Metadata
            | Rerun::PortClosed
            | Rerun::RecordedHolder
            | Rerun::Poisoned
            | Rerun::Unwound
            | Rerun::RoleUnsettled
            | Rerun::Records
            | Rerun::Unactivated
            | Rerun::Withdrawn
            | Rerun::Planned
            | Rerun::TimeNamespace
            | Rerun::Cleared => Ended::Rerun,
        };
        assert_eq!(Ended::from(&Exit::Rerun(cause)), label, "{cause:?}");
    }
}

/// Each `QUOTE_SITES` tuple identifies a runbook, a section heading, and the fault text that section must quote.
const QUOTE_SITES: [(&str, &str, &str); 4] = [
    (
        "RB-blocker.md",
        "### Step 2: Read the owner's recovery fields",
        super::duties::MISBOUND,
    ),
    (
        "RB-blocker.md",
        "## A tenure withdrawn with no flip request and no hold",
        super::duties::MISBOUND,
    ),
    (
        "RB-blocker.md",
        "## A volume whose stored format this build refuses",
        super::serve::SINGLE_REACH_FOREIGN,
    ),
    (
        "RB-blocker.md",
        "### Step M1: Recognise the refusal",
        super::serve::SINGLE_REACH_FOREIGN,
    ),
];

const RUNBOOK_BOUND: u64 = 1 << 20;

const RUNBOOK_ENTRIES: usize = 256;

const RUNBOOKS_BOUND: u64 = 16 << 20;

#[test]
fn the_failover_runbooks_quote_the_duties_and_serve_fault_texts_as_the_code_writes_them() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover");
    let runbooks = runbooks(&dir).unwrap_or_else(|error| panic!("{error}"));
    if let Err(error) = judged(&runbooks, &QUOTE_SITES) {
        panic!("{error}");
    }
}

/// `runbooks` pairs each `.md` filename with its UTF-8 contents. Errors identify the affected path.
fn runbooks(dir: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let named = |path: &std::path::Path, error: &dyn std::fmt::Display| {
        format!("{}: {error}", path.display())
    };
    let status = std::fs::symlink_metadata(dir).map_err(|error| named(dir, &error))?;
    if !status.is_dir() {
        return Err(named(dir, &"no directory"));
    }
    let (mut found, mut listed, mut taken) = (Vec::new(), 0, 0_u64);
    for entry in std::fs::read_dir(dir).map_err(|error| named(dir, &error))? {
        let entry = entry.map_err(|error| named(dir, &error))?;
        listed += 1;
        if listed > RUNBOOK_ENTRIES {
            return Err(named(dir, &format!("over {RUNBOOK_ENTRIES} entries")));
        }
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        let kind = entry.file_type().map_err(|error| named(&path, &error))?;
        if !kind.is_file() {
            return Err(named(&path, &"no regular file"));
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
            .map_err(|error| named(&path, &error))?;
        let opened = file.metadata().map_err(|error| named(&path, &error))?;
        if !opened.is_file() {
            return Err(named(&path, &"the opened entry is no regular file"));
        }
        let mut bytes = Vec::new();
        file.take(RUNBOOK_BOUND + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| named(&path, &error))?;
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > RUNBOOK_BOUND {
            return Err(named(&path, &format!("over {RUNBOOK_BOUND} bytes")));
        }
        taken = taken.saturating_add(size);
        if taken > RUNBOOKS_BOUND {
            return Err(named(dir, &format!("runbooks over {RUNBOOKS_BOUND} bytes")));
        }
        let text = String::from_utf8(bytes).map_err(|error| named(&path, &error))?;
        found.push((entry.file_name().to_string_lossy().into_owned(), text));
    }
    Ok(found)
}

fn judged(runbooks: &[(String, String)], sites: &[(&str, &str, &str)]) -> Result<(), String> {
    for &(runbook, heading, text) in sites {
        let (_, page) = (runbooks.iter())
            .find(|(name, _)| name == runbook)
            .ok_or_else(|| format!("no runbook {runbook}"))?;
        let mut lines = page.lines().skip_while(|line| line.trim_end() != heading);
        if lines.next().is_none() {
            return Err(format!("{runbook}: no heading `{heading}`"));
        }
        let section: Vec<&str> = lines
            .take_while(|line| !line.starts_with('#'))
            .flat_map(str::split_whitespace)
            .collect();
        if !section.join(" ").contains(&format!("`{text}`")) {
            return Err(format!(
                "{runbook}: the section `{heading}` does not quote `{text}`"
            ));
        }
    }
    Ok(())
}

fn one(text: &str) -> Vec<(String, String)> {
    vec![("RB-control.md".to_owned(), text.to_owned())]
}

#[test]
fn each_operator_site_quotes_its_own_fault_text() {
    let [misbound, foreign] = [super::duties::MISBOUND, super::serve::SINGLE_REACH_FOREIGN];
    let sites = [
        ("RB-control.md", "## Holder", misbound),
        ("RB-control.md", "## Format", foreign),
    ];
    let page = |holder: &str, format: &str| {
        format!("# Control\n\n## Holder\n\n{holder}\n\n## Format\n\n{format}\n")
    };
    let quoted = |text: &str| format!("read `{text}`");
    let lacks = |heading: &str, text: &str| {
        Err(format!(
            "RB-control.md: the section `{heading}` does not quote `{text}`"
        ))
    };
    let wrapped = misbound.replacen(' ', "\n  ", 2);
    assert_ne!(wrapped, misbound, "premise: the wrapped quote spans lines");
    let rows = [
        (
            "each site quotes its text",
            page(&quoted(misbound), &quoted(foreign)),
            Ok(()),
        ),
        (
            "a quote wrapped across lines reads with its white space joined",
            page(&quoted(&wrapped), &quoted(foreign)),
            Ok(()),
        ),
        (
            "a site that quotes the other site's text",
            page(&quoted(misbound), &quoted(misbound)),
            lacks("## Format", foreign),
        ),
        (
            "a quote that lost a character",
            page(&quoted(&misbound[1..]), &quoted(foreign)),
            lacks("## Holder", misbound),
        ),
        (
            "a text outside backticks",
            page(&format!("read {misbound}"), &quoted(foreign)),
            lacks("## Holder", misbound),
        ),
        (
            "a text quoted with more words in its span",
            page(&format!("read `{misbound} still`"), &quoted(foreign)),
            lacks("## Holder", misbound),
        ),
        (
            "a quote that stands behind the section's next heading",
            page(
                "read on",
                &format!("{} and {}", quoted(misbound), quoted(foreign)),
            ),
            lacks("## Holder", misbound),
        ),
        (
            "a page without the site's heading",
            page(&quoted(misbound), &quoted(foreign)).replace("## Format", "## Formats"),
            Err("RB-control.md: no heading `## Format`".to_owned()),
        ),
    ];
    for (case, text, verdict) in rows {
        assert_eq!(judged(&one(&text), &sites), verdict, "{case}");
    }
    assert_eq!(
        judged(&[], &sites),
        Err("no runbook RB-control.md".to_owned()),
        "a site whose runbook was not read"
    );
}

/// A directory of one case, removed with its entries when the case ends. This `Scratch` stays apart
/// from the tools crate's checked helper: that helper is test-build code of the tools crate, and this
/// crate has no dependency edge to it.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_runbook_reader_refuses_a_pipe_a_link_and_an_oversized_file_by_name() {
    let own = || {
        Scratch(crate::scratch::own_dir(
            &std::env::temp_dir(),
            "runbooks",
            0o700,
        ))
    };
    let pipe = own();
    let path = std::ffi::CString::new(pipe.0.join("pipe.md").into_os_string().into_encoded_bytes())
        .expect("premise: the path holds no NUL");
    // SAFETY: `path` is a NUL-terminated path that outlives the call.
    assert_eq!(
        unsafe { libc::mkfifo(path.as_ptr(), 0o600) },
        0,
        "premise: the pipe is made"
    );
    let refused = runbooks(&pipe.0).expect_err("a pipe is refused");
    assert!(refused.ends_with("pipe.md: no regular file"), "{refused}");
    let link = own();
    std::fs::write(link.0.join("target.txt"), "a page\n").expect("premise: the target is written");
    std::os::unix::fs::symlink("target.txt", link.0.join("link.md"))
        .expect("premise: the link is made");
    let refused = runbooks(&link.0).expect_err("a link is refused");
    assert!(refused.ends_with("link.md: no regular file"), "{refused}");
    let large = own();
    let bytes = vec![b'a'; usize::try_from(RUNBOOK_BOUND).expect("the bound fits") + 1];
    std::fs::write(large.0.join("large.md"), bytes).expect("premise: the file is written");
    let refused = runbooks(&large.0).expect_err("an oversized file is refused");
    assert!(
        refused.ends_with(&format!("large.md: over {RUNBOOK_BOUND} bytes")),
        "{refused}"
    );
    let linked = own();
    std::os::unix::fs::symlink(&large.0, linked.0.join("dir")).expect("premise: the link is made");
    let refused = runbooks(&linked.0.join("dir")).expect_err("a linked directory is refused");
    assert!(refused.ends_with("dir: no directory"), "{refused}");
}
