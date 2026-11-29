use std::io::{self, Write};

use kestrike_tools::host_stop::{Delivered, Signal};

use crate::fis_support::close_out::{Campaigned, store};
use crate::fis_support::episode::Scene;
use crate::fis_support::service::Run;

const LATENCY: &str = "fis-read-latency";

const BOTH: [&str; 3] = ["campaign", "--profiles", "fis-read-latency fis-pause"];

struct Delivering {
    lines: Vec<u8>,
    delivered: Option<(&'static Delivered, &'static str)>,
}

impl Write for Delivering {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.lines.extend_from_slice(bytes);
        if let Some((delivered, line)) = self.delivered
            && String::from_utf8_lossy(&self.lines).contains(line)
        {
            delivered.deliver(Signal::Terminate);
            self.delivered = None;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn campaign(
    label: &str,
    run: Run,
    signal_at: Option<&'static str>,
) -> (Campaigned, String, &'static Delivered) {
    let mut scene = Scene::new(label, LATENCY);
    let delivered = store();
    scene.signals = Some(delivered);
    let mut out = Delivering {
        lines: Vec::new(),
        delivered: signal_at.map(|line| (delivered, line)),
    };
    let ran = scene.campaigned(run, Vec::new(), "e1-fis-read-latency", &BOTH, &mut out);
    let shown = String::from_utf8(out.lines).expect("the lines are UTF-8");
    (ran, shown, delivered)
}

#[test]
fn a_signal_recorded_between_two_episodes_ends_the_campaign_before_the_next_starts() {
    let (ran, out, delivered) = campaign(
        "campaign-signal",
        Run::default(),
        Some("fis-read-latency: HELD\n"),
    );
    assert_eq!(ran.code, 5, "{out}{}", ran.err);
    assert_eq!(
        out,
        "fis-read-latency: HELD\n\
         - fis-write-latency: unrun; this host is not provisioned for it\n\
         - fis-pause: unrun; the campaign was interrupted\n\
         - fis-family-stop: unrun; this host is not provisioned for it\n\
         - fis-read-latency-multi-attach: unrun; this host is not provisioned for it\n\
         - fis-write-latency-multi-attach: unrun; this host is not provisioned for it\n\
         - fis-family-stop-multi-attach: unrun; this host is not provisioned for it\n\
         - the matrix credits only with every profile HELD; 6 unrun\n"
    );
    assert_eq!(
        ran.calls.iter().filter(|call| *call == "fis start-experiment").count(),
        1,
        "no later profile was injected: {:?}",
        ran.calls
    );
    assert_eq!(delivered.stored(), Some(Signal::Terminate));
}

#[test]
fn a_campaign_with_no_signal_between_its_episodes_runs_the_next_profile() {
    let (ran, out, delivered) = campaign("campaign-quiet", Run::default(), None);
    assert!(out.starts_with("fis-read-latency: HELD\n"), "{out}{}", ran.err);
    assert!(out.contains("\nfis-pause: "), "the next profile ran: {out}");
    assert!(!out.contains("the campaign was interrupted"), "{out}");
    assert_eq!(delivered.stored(), None);
}
