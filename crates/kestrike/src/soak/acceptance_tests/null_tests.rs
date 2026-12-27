use super::*;

const KEPT: &str = "attach: SpdkAttachError::Connect\nkestrike: the refused attach kept the controller attached with its stop unproven";

#[test]
fn the_acceptance_step_parks_behind_a_null_connect_inside_its_deadline_only_where_the_library_kept_its_controller()
 {
    child(
        "null_tests::the_acceptance_step_parks_behind_a_null_connect_inside_its_deadline_only_where_the_library_kept_its_controller",
        || {
            for (claimed_ahead, bdf) in [(false, "0000:5d:1c.0"), (true, "0000:5d:1c.1")] {
                let step = apart(bdf, move |hooks| {
                    hooks.claimed = claimed_ahead;
                    Scripted::unconnected(true);
                });
                let (why, log, undone) = step.held();
                assert_eq!(why, KEPT, "{bdf}");
                assert_eq!(log, [Call::ConnectOptions, Call::Connect], "{bdf}");
                assert_eq!(
                    undone,
                    [],
                    "{bdf}: the park undid no step of the registration"
                );
                assert!(
                    claimed(&step.locks, bdf),
                    "{bdf}: the device lock stays held"
                );
                assert!(scripted_attached(bdf), "{bdf}: the address stays attached");
                assert_eq!(step.written(), "", "{bdf}: the parked step printed nothing");
                assert_eq!(step.contained(), 0, "{bdf}: no deadline expired");
                assert!(
                    !step.stepping.is_finished(),
                    "{bdf}: the owner stays parked"
                );
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{bdf}");
            }
            for (claimed_ahead, bdf) in [(false, "0000:5d:1c.2"), (true, "0000:5d:1c.3")] {
                let step = apart(bdf, move |hooks| {
                    hooks.claimed = claimed_ahead;
                    Scripted::unconnected(false);
                });
                let (outcome, log, attached, held) = step
                    .ended
                    .recv_timeout(SETTLED)
                    .expect("the step returns behind a connect that kept nothing");
                assert_eq!(outcome, Ok(Judged::Refused), "{bdf}");
                assert_eq!(log, [Call::ConnectOptions, Call::Connect], "{bdf}");
                assert!(!attached, "{bdf}: the refusal freed the address");
                assert!(!held, "{bdf}: the step released the device lock");
                let written = step.written();
                assert!(
                    written.contains(&SpdkAttachError::Connect.to_string()),
                    "{bdf}: the step printed its refusal: {written}"
                );
                assert_eq!(step.contained(), 0, "{bdf}: no deadline expired");
            }
        },
    );
}
