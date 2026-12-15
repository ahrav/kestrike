use super::exit::{Exit, Refusal, Rerun};
use crate::failover::restart::Check;
use crate::failover::retire::Target;
use crate::storage::store_tests::record;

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
    for cause in [
        Rerun::ControllerEvent,
        Rerun::RecordedHolder,
        Rerun::Poisoned,
        Rerun::Unwound,
        Rerun::Takeover,
        Rerun::Records,
        Rerun::RoleChanged,
        Rerun::Records,
        Rerun::Unactivated,
        Rerun::Withdrawn,
        Rerun::Planned,
    ] {
        assert!(!Exit::Rerun(cause).parks(), "{cause:?}");
    }
}

#[test]
fn the_failover_runbooks_quote_the_duties_and_serve_fault_texts_as_the_code_writes_them() {
    let texts = [super::duties::MISBOUND, super::serve::SINGLE_REACH_FOREIGN];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover");
    let mut quoted = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("the failover runbooks") {
        let path = entry.expect("a runbook entry").path();
        if path.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a runbook reads as text");
        let mut fenced = false;
        let prose: String = (text.lines())
            .filter(|line| {
                fenced ^= line.trim_start().starts_with("```");
                !fenced && !line.trim_start().starts_with("```")
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            prose.matches('`').count() % 2,
            0,
            "{}: an unpaired backtick shifts every quoted span behind it",
            path.display()
        );
        for span in prose.split('`').skip(1).step_by(2) {
            if span.starts_with("duties: ") || span.starts_with("serve: ") {
                assert!(
                    texts.contains(&span),
                    "{}: `{span}` is no fault text of the code",
                    path.display()
                );
                quoted.push(span.to_owned());
            }
        }
    }
    for text in texts {
        assert!(
            quoted.iter().any(|span| span == text),
            "no failover runbook quotes `{text}`"
        );
    }
}
