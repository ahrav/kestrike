use super::unconfirmed;
use crate::fis_controller::marker::Progress;
use crate::fis_controller::section::{Opening, Section};
use crate::json::Value;
use crate::text::Text;

fn section() -> Section {
    Section::new(Opening {
        profile: Text::from("fis-read-latency"),
        episode: Text::from("e1"),
        action: Value::Null,
        attachment: Value::Null,
        targets: Value::Array(Vec::new()),
        test_timeout_io_us: Value::Null,
        production_timeout_io_us: Value::Null,
        kernel_nvme_io_timeout: None,
    })
}

fn flagged(progress: &Progress) -> bool {
    let mut section = section();
    unconfirmed(&mut section, progress, Text::from("OSError: gone"));
    assert_eq!(
        section.get("cleanup_failure"),
        Some(&Value::String(Text::from("OSError: gone")))
    );
    assert_eq!(
        section.get("first_failure"),
        Some(&Value::String(Text::from("cleanup failed: OSError: gone")))
    );
    section.get("fault_end_unconfirmed") == Some(&Value::Bool(true))
}

#[test]
fn an_escaped_cleanup_failure_leaves_an_experiment_or_a_start_request_without_a_confirmed_restoration_unconfirmed()
 {
    let experiment = |restoration| Progress {
        experiment_id: Some(Text::from("EXP9")),
        restoration,
        ..Progress::default()
    };
    assert!(flagged(&experiment(None)));
    assert!(flagged(&experiment(Some(false))));
    assert!(!flagged(&experiment(Some(true))));
    let requested = |restoration| Progress {
        requested: true,
        restoration,
        ..Progress::default()
    };
    assert!(flagged(&requested(None)));
    assert!(!flagged(&requested(Some(true))));
    assert!(!flagged(&Progress::default()));
}

#[test]
fn an_escaped_cleanup_failure_leaves_a_template_not_confirmed_gone_unconfirmed_under_its_tag() {
    let template = |template_gone| Progress {
        lost_creation: Some(Text::from("template-1")),
        template_gone,
        ..Progress::default()
    };
    assert!(flagged(&template(false)));
    assert!(!flagged(&template(true)));
    let mut section = section();
    unconfirmed(&mut section, &template(false), Text::from("OSError: gone"));
    assert_eq!(
        section.get("template_unconfirmed"),
        Some(&Value::String(Text::from("template-1")))
    );
}
