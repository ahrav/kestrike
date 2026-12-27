#![cfg(target_os = "linux")]

use crate::quint_family_cli::{Refusal, Sources, check_with};

#[test]
fn session_and_creation_replay_their_recorded_cli_results() {
    let refusals = ["typecheck-error", "child-nonzero"].map(|id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    });
    for (family, count, sources, document) in [
        (
            "session",
            43,
            Sources {
                module_path: "quint/check.py",
                module_blob: "8747df080ea10438b2836b802fe1524cc37038d0",
                model_path: "quint/session.qnt",
                model_blob: "1f9be188ed7f3906c001d8d31a7858a497e6644c",
            },
            include_str!("quint_session_cli_recorded.json"),
        ),
        (
            "creation",
            39,
            Sources {
                module_path: "quint/creation_check.py",
                module_blob: "80b1ce6fd22361cacf76cb06313262620ff9d3c9",
                model_path: "quint/creation.qnt",
                model_blob: "799c00e771eeff0c3bae583c5d2a33550fb296ad",
            },
            include_str!("quint_creation_cli_recorded.json"),
        ),
    ] {
        check_with(family, count, sources, &refusals, document);
    }
}
