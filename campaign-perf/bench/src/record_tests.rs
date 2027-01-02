use crate::inputs::Kind;
use crate::record::{Launched, Record};

/// A record in the form that the measure writes for a run of exit 0: one line, its members in the order of their names.
pub(crate) const WRITTEN: &str = r#"{"authority":"fixture","class":"characterization","clock":"scripted","clock_cause":null,"commit":"0123456789abcdef0123456789abcdef01234567","commit_patches":"cc","compare":"edges","coverage":"harness","cpus":{"owner":3,"recovery":31},"cut":null,"cycle":1,"executable_sha256":"ee","exit":0,"form":1,"generator":{"compared_bytes":2932928189,"hit_bytes":168659701190,"pattern_bytes":67108864,"pattern_us":14007,"share_ppm":10202,"span_us":60000366},"hugepages":null,"install_patches":"cc","io":{"buffer_bytes":131072,"write_join":0},"journal":"closed","judge":null,"kernel_read":"ok","kind":"nvme","limit":null,"load_end":"1.70 3.02 3.55","load_source":"/proc/loadavg","measures":8,"opens":[{"clock_wait_us":null,"fallback":null,"label":"committed","open":"cold"}],"phases":["load","steady","saturation","restart","refill"],"run":"check-1-2-3","rustc":"rustc 1.99.0 (b940084d7 2026-09-28)","samples_sha256":"dd","seed":3,"shape":{"buffer_bytes":131072,"sha256":"bb","write_join":0},"shape_selected":true,"targets_sha256":null,"verdict":null,"warm":{"install_run":1048576},"workload_sha256":"ab"}"#;

fn launched() -> Launched {
    Launched {
        run: "check-1-2-3".to_owned(),
        kind: Kind::Nvme,
        seed: 3,
        workload_sha256: "ab".to_owned(),
        shape_sha256: "bb".to_owned(),
        compare: "edges",
        executable_sha256: "ee".to_owned(),
    }
}

fn refused(rows: &[(&str, &str, &str)]) {
    for (from, to, name) in rows {
        assert_eq!(WRITTEN.matches(from).count(), 1, "{from}");
        let refusal = Record::of(&WRITTEN.replace(from, to), &launched()).err();
        let refusal = refusal.unwrap_or_else(|| panic!("{to} is admitted"));
        assert!(
            refusal.contains(&format!("another {name} than")),
            "{refusal}"
        );
    }
}

#[test]
fn a_record_as_the_measure_writes_it_gives_its_digest_and_its_generator() {
    let record = Record::of(WRITTEN, &launched()).expect("the record reads");
    assert_eq!(record.samples_sha256(), Ok("dd"));
    let generator = record.generator().expect("a generator");
    let share = generator
        .member("share_ppm")
        .and_then(|share| share.whole());
    assert_eq!(share, Some(10_202));
}

#[test]
fn a_record_of_another_run_kind_seed_workload_or_shape_is_refused() {
    refused(&[
        (r#""run":"check-1-2-3""#, r#""run":"check-1-2-4""#, "run"),
        (r#""kind":"nvme""#, r#""kind":"ebs""#, "kind"),
        (r#""seed":3"#, r#""seed":4"#, "seed"),
        (
            r#""workload_sha256":"ab""#,
            r#""workload_sha256":"ac""#,
            "workload",
        ),
        (r#""sha256":"bb""#, r#""sha256":"bc""#, "shape"),
        (r#","sha256":"bb""#, "", "shape"),
        (
            r#""executable_sha256":"ee""#,
            r#""executable_sha256":"ef""#,
            "executable",
        ),
        (r#""executable_sha256":"ee","#, "", "executable"),
    ]);
    let undated = WRITTEN.replace(r#""samples_sha256":"dd""#, r#""samples_sha256":null"#);
    let record = Record::of(&undated, &launched()).expect("the record reads");
    assert!(record.samples_sha256().is_err());
    assert!(Record::of("{}", &launched()).is_err() && Record::of("", &launched()).is_err());
}

#[test]
fn a_record_of_another_compare_clock_form_or_exit_or_with_one_of_the_four_absent_is_refused() {
    refused(&[
        (r#""compare":"edges""#, r#""compare":"whole""#, "compare"),
        (r#""compare":"edges","#, "", "compare"),
        (r#""clock":"scripted""#, r#""clock":"segment""#, "clock"),
        (r#""clock":"scripted","#, "", "clock"),
        (r#""form":1"#, r#""form":2"#, "form"),
        (r#""form":1,"#, "", "form"),
        (r#""exit":0"#, r#""exit":1"#, "exit"),
        (r#""exit":0,"#, "", "exit"),
    ]);
    let whole = Launched {
        compare: "whole",
        ..launched()
    };
    let stated = WRITTEN.replace(r#""compare":"edges""#, r#""compare":"whole""#);
    assert!(Record::of(&stated, &whole).is_ok());
    let refusal = Record::of(WRITTEN, &whole).err();
    assert_eq!(
        refusal.as_deref(),
        Some("the record is of another compare than whole")
    );
}
