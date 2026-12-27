use super::*;

fn forms(unit: u64) -> Vec<Form> {
    let bads = [Bad::Failed, Bad::Short, Bad::Lying, Bad::Other(other(unit))];
    let mut forms = Vec::new();
    for bad in bads {
        forms.extend([
            Form::Once(bad),
            Form::Second(bad),
            Form::Twice(bad),
            Form::Always(bad),
        ]);
        let others = bads.into_iter().filter(|second| *second != bad);
        forms.extend(others.map(|second| Form::Each(bad, second)));
    }
    forms
}

fn expected(block: bool, form: Form) -> &'static [&'static str] {
    let alike = matches!(
        form,
        Form::Twice(Bad::Lying | Bad::Other(_)) | Form::Always(Bad::Lying | Bad::Other(_))
    );
    match form {
        Form::Second(_) => &["whole"],
        Form::Always(Bad::Failed | Bad::Short) => &["held", "held", "held"],
        _ if alike && block => &["dropped", "none"],
        _ if alike => &["whole"],
        _ => &["held", "whole"],
    }
}

fn start(inc: &Inc, base: &Base) -> Result<&'static str, String> {
    match &inc.opened {
        Opened::Short(end) => {
            if !inc.wrote.is_empty() {
                return Err(format!("a short start wrote {:?}", inc.wrote));
            }
            match (end.fell.as_str(), inc.after.checkpoint.is_some()) {
                ("Dropped", false) => Ok("dropped"),
                (_, true) if inc.after.checkpoint == inc.before.checkpoint => Ok("held"),
                (fell, named) => Err(format!("a short start fell {fell} with named={named}")),
            }
        }
        Opened::Live(ran) => {
            let served = tally(ran, &base.world.held, &base.ever);
            if served == whole(&base.world.held) {
                Ok("whole")
            } else if served == cold(&base.world.held) {
                Ok("none")
            } else {
                Err(format!("a start served a part of the ledger: {served:?}"))
            }
        }
    }
}

#[test]
fn each_form_of_one_fault_at_unit_0_and_at_a_block_holds_or_serves_the_whole_ledger() {
    let base = base(1);
    let mut broken = Vec::new();
    for (block, unit) in [(false, base.slot[0]), (true, base.certified[0])] {
        for form in forms(unit) {
            let mut world = base.world.fork();
            let incs = recover(&mut world, (unit, form), [3, 0]);
            let starts: Result<Vec<&str>, String> =
                incs.iter().map(|inc| start(inc, &base)).collect();
            if starts.as_deref() != Ok(expected(block, form)) {
                broken.push(format!("unit {unit} {form:?}: {starts:?}"));
            }
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
}
