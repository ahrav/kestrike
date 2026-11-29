use std::cell::RefCell;
use std::fs;
use std::sync::LazyLock;

use super::{Admitted, admit};
use crate::hit_gate::run_support::{
    EPISODE, Run, address, as_object_mut, as_text, assert_prefix, assert_refusal, assert_samples,
    at, at_mut, number, parsed, stand_in, text,
};
use crate::hit_gate::test_support::{CANDIDATE, DIGEST, MAIN, SEED, document};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Value> =
    LazyLock::new(|| parsed(include_str!("admission_recorded.json")));

fn recorded(name: &str) -> &'static Value {
    at(at(&RECORDED, "cases"), name)
}

type RunEdit<'a> = &'a dyn Fn(&mut Object, &Run);
type Arrange<'a> = &'a dyn Fn(&mut Run);

struct Setup<'a> {
    written: &'a str,
    id: &'a str,
    edit: Arrange<'a>,
    run: RunEdit<'a>,
    text: Option<&'a dyn Fn(&Run) -> String>,
}

const SETUP: Setup<'static> = Setup {
    written: MAIN,
    id: EPISODE,
    edit: &|_| {},
    run: &|_, _| {},
    text: None,
};

fn arranged(setup: &Setup<'_>) -> (Result<Admitted, Refusal>, Run) {
    let mut run = Run::new();
    let samples = match setup.text {
        Some(text) => text(&run),
        None => run.samples_text(200, text("none"), None, &[]),
    };
    let mut written = run.write_run(EPISODE, setup.written, &samples, 25_000, 1);
    (setup.edit)(&mut run);
    (setup.run)(&mut written, &run);
    let result = admit(
        &stand_in,
        &run.document,
        &Text::from(DIGEST),
        &written,
        &Text::from(setup.id),
        &Text::from(MAIN),
        SEED,
    );
    (result, run)
}

fn assert_admitted(admitted: &Admitted, recorded: &Value, name: &str) {
    assert_samples(admitted.samples(), at(recorded, "samples"), name);
    assert_eq!(*at(recorded, "source"), number(admitted.source()), "{name}");
    assert_eq!(at(recorded, "previous"), admitted.previous(), "{name}");
    assert_eq!(
        admitted.file().to_string(),
        as_text(at(recorded, "file")),
        "{name}"
    );
    assert_eq!(admitted.lines(), as_text(at(recorded, "lines")), "{name}");
    let (slots, source) = admitted.plan();
    assert_eq!(
        *at(recorded, "plan"),
        Value::Array(vec![number(slots), number(source)]),
        "{name}"
    );
    let identity = Value::Array(
        admitted
            .identity()
            .iter()
            .map(|(key, value)| Value::Array(vec![key.clone(), value.clone()]))
            .collect(),
    );
    assert_eq!(*at(recorded, "identity"), identity, "{name}");
    assert_eq!(
        at(recorded, "dependencies"),
        admitted.dependencies(),
        "{name}"
    );
}

fn check(name: &str, setup: &Setup<'_>) -> Result<Admitted, Refusal> {
    let (result, run) = arranged(setup);
    let gate = recorded(name);
    match &result {
        Ok(admitted) => assert_admitted(admitted, gate, name),
        Err(refusal) => assert_refusal(refusal, gate, run.dir(), name),
    }
    result
}

fn role(name: &'static str, edit: impl Fn(&mut Value) + 'static) -> impl Fn(&mut Run) {
    move |run| run.edit_receipt(EPISODE, name, &edit)
}

fn first_case(hardware: &mut Value) -> &mut Object {
    let Value::Array(cases) = at_mut(hardware, "cases") else {
        panic!("the section holds its cases");
    };
    as_object_mut(&mut cases[0])
}

fn mapping(name: &'static str, key: &'static str, value: Value) -> impl Fn(&mut Run) {
    role(name, move |hardware| {
        let case = first_case(hardware);
        as_object_mut(
            case.get_mut("mappings")
                .expect("the case holds its mappings"),
        )
        .insert(key, value.clone());
    })
}

fn inputs(name: &'static str, value: Value) -> impl Fn(&mut Run) {
    role(name, move |hardware| {
        let case = first_case(hardware);
        as_object_mut(case.get_mut("inputs").expect("the case holds its inputs"))
            .insert("KESTRIKE_PEER", value.clone());
    })
}

fn set(name: &'static str, key: &'static str, value: Value) -> impl Fn(&mut Run) {
    role(name, move |hardware| {
        as_object_mut(hardware).insert(key, value.clone())
    })
}

fn extra_receipt(run: &Run, name: &str, edit: impl FnOnce(&mut Object)) -> Value {
    let receipt =
        parsed(&fs::read_to_string(run.receipt_path(EPISODE, "owner")).expect("the receipt reads"));
    let mut hardware = at(&receipt, "hardware").clone();
    edit(as_object_mut(&mut hardware));
    let mut written = Object::new();
    written.insert("hardware", hardware);
    let path = run.receipt_path(EPISODE, name);
    fs::write(&path, json::line(&Value::Object(written))).expect("the receipt is written");
    text(path.to_str().expect("the scratch path is UTF-8"))
}

fn receipts(written: &mut Object) -> &mut Vec<Value> {
    match written.get_mut("receipts") {
        Some(Value::Array(receipts)) => receipts,
        other => panic!("the run's receipts are a list, not {other:?}"),
    }
}

#[test]
fn a_run_whose_receipts_credit_and_bind_is_admitted() {
    let admitted = check("a_run_whose_receipts_credit_and_bind_is_admitted", &SETUP)
        .expect("the run is admitted");
    assert_eq!(admitted.samples().len(), 25_000);
}

#[test]
fn each_refusal_of_the_admission_fires_alone() {
    let build = set(
        "client",
        "build_environment",
        parsed(r#"{"CARGO_PROFILE_DEV_OPT_LEVEL": "1"}"#),
    );
    let host = set("owner", "host", parsed("{}"));
    let volume = mapping("owner", "volume", text(""));
    let after = role("owner", |hardware| {
        first_case(hardware).insert("mappings_after", text(&"e".repeat(64)));
    });
    let no_address = mapping("owner", "address", text(""));
    let unbound = mapping("owner", "volume", Value::Null);
    let shared_host = set("client", "host", parsed(r#"{"instance": "i-owner"}"#));
    let shared_address = mapping("client", "address", text(address("owner")));
    let routed = inputs("client", text("10.0.1.9"));
    let two = inputs("owner", text("10.0.1.7, 10.0.1.8"));
    let no_text = inputs("owner", number(7));
    let rows: [(&str, Setup<'_>); 13] = [
        (
            "741 uncredited",
            Setup {
                written: CANDIDATE,
                ..SETUP
            },
        ),
        ("744 another episode", Setup { id: "r1", ..SETUP }),
        (
            "748 another build environment",
            Setup {
                edit: &build,
                ..SETUP
            },
        ),
        (
            "753 no host instance",
            Setup {
                edit: &host,
                ..SETUP
            },
        ),
        (
            "757 a malformed volume",
            Setup {
                edit: &volume,
                ..SETUP
            },
        ),
        (
            "761 another mappings digest at the end",
            Setup {
                edit: &after,
                ..SETUP
            },
        ),
        (
            "765 no ENI address",
            Setup {
                edit: &no_address,
                ..SETUP
            },
        ),
        (
            "771 no bound volume",
            Setup {
                edit: &unbound,
                ..SETUP
            },
        ),
        (
            "775 a shared host",
            Setup {
                edit: &shared_host,
                ..SETUP
            },
        ),
        (
            "775 a shared ENI address",
            Setup {
                edit: &shared_address,
                ..SETUP
            },
        ),
        (
            "779 a client routed elsewhere",
            Setup {
                edit: &routed,
                ..SETUP
            },
        ),
        (
            "784 an owner listing two peers",
            Setup {
                edit: &two,
                ..SETUP
            },
        ),
        (
            "784 a peer that is no text",
            Setup {
                edit: &no_text,
                ..SETUP
            },
        ),
    ];
    for (name, setup) in rows {
        let name = format!("each_refusal_of_the_admission_fires_alone/{name}");
        let refusal = check(&name, &setup).expect_err(&name);
        assert_eq!(refusal.kind(), Kind::Refused, "{name}");
    }
}

#[test]
fn an_owner_peer_is_trimmed_of_its_spaces() {
    let spaced = inputs("owner", text(" 10.0.1.7 "));
    check(
        "an_owner_peer_is_trimmed_of_its_spaces",
        &Setup {
            edit: &spaced,
            ..SETUP
        },
    )
    .expect("a trimmed peer is the client");
}

#[test]
fn a_receipt_that_cannot_be_read_or_is_no_json_is_refused() {
    let absent = |written: &mut Object, run: &Run| {
        let path = run.dir().join("absent");
        receipts(written).insert(0, text(path.to_str().expect("the scratch path is UTF-8")));
    };
    let number_path = |written: &mut Object, _: &Run| written.insert("receipts", parsed("[3]"));
    let surrogate =
        |written: &mut Object, _: &Run| written.insert("receipts", parsed(r#"["\ud800"]"#));
    let rows: [(&str, RunEdit<'_>, &str); 3] = [
        (
            "absent",
            &absent,
            "receipt '{dir}/absent' is unreadable: No such file or directory",
        ),
        (
            "a number path",
            &number_path,
            "receipt 3 is unreadable: the path is no text",
        ),
        (
            "a lone surrogate",
            &surrogate,
            "receipt '\\ud800' is unreadable: the path holds a surrogate that names no file",
        ),
    ];
    for (name, edit, own) in rows {
        let (result, run) = arranged(&Setup { run: edit, ..SETUP });
        let name = format!("a_receipt_that_cannot_be_read_or_is_no_json_is_refused/{name}");
        let refusal = result.expect_err(&name);
        assert_prefix(
            &refusal,
            recorded(&name),
            run.dir(),
            "is unreadable: ",
            own,
            &name,
        );
    }
    let garbled = |run: &mut Run| {
        fs::write(run.receipt_path(EPISODE, "owner"), "not json").expect("the receipt is written");
    };
    let (result, run) = arranged(&Setup {
        edit: &garbled,
        ..SETUP
    });
    let name = "a_receipt_that_cannot_be_read_or_is_no_json_is_refused/no json";
    let refusal = result.expect_err(name);
    let own = "receipt {dir}/r0.owner.json is not JSON: expected a value at byte 0";
    assert_prefix(
        &refusal,
        recorded(name),
        run.dir(),
        "is not JSON: ",
        own,
        name,
    );
}

#[test]
fn receipts_are_iterated_whatever_their_kind() {
    let (result, run) = arranged(&Setup {
        run: &|written, _| written.insert("receipts", text("\u{298}")),
        ..SETUP
    });
    let name = "receipts_are_iterated_whatever_their_kind/a text";
    let own = "receipt '\u{298}' is unreadable: No such file or directory";
    assert_prefix(
        &result.expect_err(name),
        recorded(name),
        run.dir(),
        "is unreadable: ",
        own,
        name,
    );
    let keyed = |written: &mut Object, _: &Run| {
        let mut object = Object::new();
        for path in receipts(written).iter() {
            object.insert(Text::from(as_text(path)), number(1));
        }
        written.insert("receipts", Value::Object(object));
    };
    check(
        "receipts_are_iterated_whatever_their_kind/an object",
        &Setup {
            run: &keyed,
            ..SETUP
        },
    )
    .expect("the object's keys name the receipts");
    let rows: [(&str, RunEdit<'_>, &str); 2] = [
        (
            "a number",
            &|written, _| written.insert("receipts", number(3)),
            "run.receipts cannot be iterated: 3",
        ),
        (
            "absent",
            &|written, _| {
                written.remove("receipts");
            },
            "run.receipts is missing",
        ),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("receipts_are_iterated_whatever_their_kind/{name}");
        let fault = check(&name, &Setup { run: edit, ..SETUP }).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

#[test]
fn the_lanes_error_is_a_fault() {
    let other = |run: &mut Run| {
        fs::write(run.receipt_path(EPISODE, "owner"), r#"{"other": 1}"#)
            .expect("the receipt is written");
    };
    let fault = check(
        "the_lanes_error_is_a_fault",
        &Setup {
            edit: &other,
            ..SETUP
        },
    )
    .expect_err("the lane errs");
    assert_eq!(
        fault.sentence().to_string(),
        "a receipt holds no hardware object"
    );
}

#[test]
fn a_receipt_with_no_role_or_a_role_that_is_no_key_is_a_fault() {
    let no_role = role("owner", |hardware| {
        as_object_mut(hardware).remove("role");
    });
    let list = set("owner", "role", parsed("[1]"));
    let rows: [(&str, Arrange<'_>, &str); 2] = [
        ("no role", &no_role, "receipt 0.hardware.role is missing"),
        ("a list", &list, "receipt 0.hardware.role is no key: list"),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("a_receipt_with_no_role_or_a_role_that_is_no_key_is_a_fault/{name}");
        let fault = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

/// `1`, `true` and `1.0` identify one role, which keeps the key and place of its first receipt and the
/// section of its last.
#[test]
fn roles_are_keyed_as_a_dict_keys_them() {
    let one_key = |written: &mut Object, run: &Run| {
        let truth = extra_receipt(run, "true", |hardware| {
            hardware.insert("role", Value::Bool(true));
            hardware.insert("host", parsed("{}"));
        });
        let float = extra_receipt(run, "float", |hardware| {
            hardware.insert("role", parsed("1.0"))
        });
        receipts(written).extend([truth, float]);
        run.edit_receipt(EPISODE, "owner", |hardware| {
            as_object_mut(hardware).insert("role", number(1));
            as_object_mut(hardware).insert("host", parsed("{}"));
        });
    };
    let admitted = check(
        "roles_are_keyed_as_a_dict_keys_them/true 1 and 1.0",
        &Setup {
            run: &one_key,
            ..SETUP
        },
    )
    .expect("the last section of the role binds");
    assert_eq!(admitted.identity()[1].0, number(1));
    let later = |written: &mut Object, run: &Run| {
        let later = extra_receipt(run, "later", |hardware| {
            hardware.insert("host", parsed(r#"{"instance": "i-later"}"#));
        });
        receipts(written).push(later);
        run.edit_receipt(EPISODE, "owner", |hardware| {
            as_object_mut(hardware).insert("host", parsed("{}"));
        });
    };
    let admitted = check(
        "roles_are_keyed_as_a_dict_keys_them/a later receipt replaces the earlier",
        &Setup {
            run: &later,
            ..SETUP
        },
    )
    .expect("the later section binds");
    assert_eq!(*at(&admitted.identity()[1].1, "instance"), text("i-later"));
}

#[test]
fn the_receipts_hold_no_section_of_the_clients_role() {
    let owner_only = |written: &mut Object, _: &Run| receipts(written).truncate(1);
    let fault = check(
        "the_receipts_hold_no_section_of_the_clients_role",
        &Setup {
            run: &owner_only,
            ..SETUP
        },
    )
    .expect_err("no client section");
    assert_eq!(
        fault.sentence().to_string(),
        "the receipts hold no section of the client's role"
    );
}

fn roles_edit(role: &'static str, ids: Value) -> impl Fn(&mut Run) {
    move |run| {
        let roles = at_mut(at_mut(run.q_mut(), "interface"), "roles");
        as_object_mut(roles).insert(role, ids.clone());
    }
}

#[test]
fn the_client_is_the_first_role_that_holds_the_cell() {
    let cell = at(at(&document(), "qualification"), "cell").clone();
    let mut keyed = Object::new();
    keyed.insert(Text::from(as_text(&cell)), number(1));
    let none = roles_edit("client", parsed(r#"["other"]"#));
    let owner_text = roles_edit("owner", text("x"));
    let client_text = roles_edit("client", cell.clone());
    let as_text_ids = |run: &mut Run| {
        owner_text(run);
        client_text(run);
    };
    let owner_object = roles_edit("owner", parsed("{}"));
    let client_object = roles_edit("client", Value::Object(keyed));
    let as_object_ids = |run: &mut Run| {
        owner_object(run);
        client_object(run);
    };
    let owner_number = roles_edit("owner", number(3));
    let rows: [(&str, Arrange<'_>, Option<&str>); 4] = [
        (
            "no role",
            &none,
            Some("no role of qualification.interface.roles holds the cell"),
        ),
        ("a text", &as_text_ids, None),
        ("an object", &as_object_ids, None),
        (
            "a number",
            &owner_number,
            Some("qualification.interface.roles holds a value in which no cell can be sought: 3"),
        ),
    ];
    for (name, edit, fault) in rows {
        let name = format!("the_client_is_the_first_role_that_holds_the_cell/{name}");
        let result = check(&name, &Setup { edit, ..SETUP });
        match fault {
            Some(sentence) => assert_eq!(
                result.expect_err(&name).sentence().to_string(),
                sentence,
                "{name}"
            ),
            None => {
                result.expect(&name);
            }
        }
    }
}

#[test]
fn a_manifest_that_lacks_a_key_is_a_fault() {
    for key in ["interface", "build_environment", "profile", "cell"] {
        let drop = move |run: &mut Run| {
            as_object_mut(run.q_mut()).remove(key);
        };
        let name = format!("a_manifest_that_lacks_a_key_is_a_fault/{key}");
        let fault = check(
            &name,
            &Setup {
                edit: &drop,
                ..SETUP
            },
        )
        .expect_err(&name);
        assert_eq!(
            fault.sentence().to_string(),
            format!("qualification.{key} is missing")
        );
    }
    let other = |run: &mut Run| as_object_mut(run.q_mut()).insert("profile", text("other"));
    let platforms = |run: &mut Run| {
        as_object_mut(&mut run.document).remove("platforms");
    };
    let rows: [(&str, Arrange<'_>, &str); 2] = [
        (
            "another profile",
            &other,
            "the manifest's profiles hold no profile of qualification.profile",
        ),
        ("platforms", &platforms, "the manifest.platforms is missing"),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("a_manifest_that_lacks_a_key_is_a_fault/{name}");
        let fault = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

#[test]
fn a_run_with_no_workload_or_one_the_manifest_lacks_is_a_fault() {
    let rows: [(&str, RunEdit<'_>); 2] = [
        ("no workload", &|written, _| {
            written.remove("workload");
        }),
        ("another workload", &|written, _| {
            written.insert("workload", text("other"))
        }),
    ];
    for (name, run) in rows {
        let name = format!("a_run_with_no_workload_or_one_the_manifest_lacks_is_a_fault/{name}");
        check(&name, &Setup { run, ..SETUP }).expect_err(&name);
    }
}

#[test]
fn a_case_or_an_observed_entry_that_is_no_object_is_a_fault() {
    let observed = role("client", |hardware| {
        let Some(Value::Array(observed)) = first_case(hardware).get_mut("observed") else {
            panic!("the case holds its observed lines");
        };
        observed.insert(0, text("x"));
    });
    let owner_case = role("owner", |hardware| {
        let Value::Array(cases) = at_mut(hardware, "cases") else {
            panic!("the section holds its cases");
        };
        cases.push(text("x"));
    });
    let rows: [(&str, Arrange<'_>, &str); 2] = [
        (
            "observed",
            &observed,
            "the cell case's observed[0] is no object: str",
        ),
        (
            "owner case",
            &owner_case,
            "a section's cases[1] is no object: str",
        ),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("a_case_or_an_observed_entry_that_is_no_object_is_a_fault/{name}");
        let fault = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

/// `admit` accepts an integer of 64 ones in `previous` because its text consists of 64 lowercase hex
/// digits. The admitted run retains the integer in `previous`.
#[test]
fn an_integer_predecessor_of_64_digits_is_admitted() {
    let ones = parsed(&"1".repeat(64));
    let samples = |run: &Run| run.samples_text(200, ones.clone(), None, &[]);
    let admitted = check(
        "an_integer_predecessor_of_64_digits_is_admitted",
        &Setup {
            text: Some(&samples),
            ..SETUP
        },
    )
    .expect("the run is admitted");
    assert_eq!(*admitted.previous(), ones);
}

#[test]
fn an_absent_toolchain_or_dependency_set_is_null() {
    for key in ["toolchain", "dependencies"] {
        let drop = role("client", move |hardware| {
            as_object_mut(hardware).remove(key);
        });
        let name = format!("an_absent_toolchain_or_dependency_set_is_null/{key}");
        check(
            &name,
            &Setup {
                edit: &drop,
                ..SETUP
            },
        )
        .expect(&name);
    }
}

fn standby(run: &Run, volume: Value) -> Value {
    extra_receipt(run, "standby", |hardware| {
        hardware.insert("role", text("standby"));
        hardware.insert("host", parsed(r#"{"instance": "i-standby"}"#));
        let Some(Value::Array(cases)) = hardware.get_mut("cases") else {
            panic!("the section holds its cases");
        };
        let mappings = as_object_mut(at_mut(&mut cases[0], "mappings"));
        mappings.insert("address", text("10.0.1.9"));
        mappings.insert("volume", volume.clone());
    })
}

/// Where two roles other than the client bind no volume, the refusal names the role whose receipt
/// comes first.
#[test]
fn three_roles_are_checked_in_the_order_of_their_receipts() {
    for (order, first) in [
        (["owner", "client", "standby"], "owner"),
        (["standby", "client", "owner"], "standby"),
    ] {
        let arrange = move |written: &mut Object, run: &Run| {
            run.edit_receipt(EPISODE, "owner", |hardware| {
                let mappings = as_object_mut(
                    first_case(hardware)
                        .get_mut("mappings")
                        .expect("the case holds mappings"),
                );
                mappings.insert("volume", Value::Null);
            });
            let third = standby(run, Value::Null);
            let paths: Vec<Value> = order
                .iter()
                .map(|role| match *role {
                    "standby" => third.clone(),
                    role => text(
                        run.receipt_path(EPISODE, role)
                            .to_str()
                            .expect("the scratch path is UTF-8"),
                    ),
                })
                .collect();
            written.insert("receipts", Value::Array(paths));
        };
        let (result, _) = arranged(&Setup {
            run: &arrange,
            ..SETUP
        });
        let refusal = result.expect_err(first);
        assert_eq!(
            refusal.sentence().to_string(),
            format!("run r0 role {first} records no bound volume"),
            "{order:?}"
        );
    }
    let bound =
        |written: &mut Object, run: &Run| receipts(written).push(standby(run, text("vol-2")));
    let (result, _) = arranged(&Setup {
        run: &bound,
        ..SETUP
    });
    assert_eq!(
        result.expect_err("two remote roles").sentence().to_string(),
        "run r0's client routes to '10.0.1.5', not role standby's address '10.0.1.9'",
        "with every volume bound the client's single peer differs from one of the two other roles"
    );
}

fn admitted_by(
    lane: &crate::hit_gate::Lane<'_>,
    written: &str,
) -> (Result<Admitted, Refusal>, Run) {
    let run = Run::new();
    let samples = run.samples_text(200, text("none"), None, &[]);
    let run_object = run.write_run(EPISODE, written, &samples, 25_000, 1);
    let result = admit(
        lane,
        &run.document,
        &Text::from(DIGEST),
        &run_object,
        &Text::from(EPISODE),
        &Text::from(MAIN),
        SEED,
    );
    (result, run)
}

#[test]
fn the_lane_judges_the_manifests_rows_and_the_decoded_receipts() {
    type Asked = (Value, Text, Value, Vec<Value>, Text, Text);
    let asked: RefCell<Option<Asked>> = RefCell::new(None);
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        *asked.borrow_mut() = Some((
            platforms.clone(),
            name.clone(),
            profile.clone(),
            receipts.to_vec(),
            digest.clone(),
            revision.clone(),
        ));
        Ok(Vec::new())
    };
    let (result, run) = admitted_by(&lane, CANDIDATE);
    result.expect("a lane that gives no reason credits the run");
    let (platforms, name, profile, receipts, digest, revision) =
        asked.take().expect("the lane was asked");
    assert_eq!(platforms, *at(&run.document, "platforms"));
    assert_eq!(Value::String(name.clone()), *at(run.q(), "profile"));
    assert_eq!(
        profile,
        *at(at(&run.document, "profiles"), as_text(&Value::String(name)))
    );
    let files: Vec<Value> = ["owner", "client"]
        .iter()
        .map(|role| {
            parsed(&fs::read_to_string(run.receipt_path(EPISODE, role)).expect("the receipt reads"))
        })
        .collect();
    assert_eq!(receipts, files);
    assert_eq!(
        (digest.to_string(), revision.to_string()),
        (DIGEST.to_owned(), MAIN.to_owned())
    );
}

#[test]
fn the_first_reason_of_the_lane_is_the_refusals() {
    let lane = |_: &Value, _: &Text, _: &Value, _: &[Value], _: &Text, _: &Text| {
        Ok(vec![Text::from("first"), Text::from("second")])
    };
    let (result, _) = admitted_by(&lane, MAIN);
    assert_eq!(
        result.expect_err("a reason refuses").sentence().to_string(),
        "run r0 is uncredited: first"
    );
    let erring =
        |_: &Value, _: &Text, _: &Value, _: &[Value], _: &Text, _: &Text| Err(Text::from("unread"));
    let (result, _) = admitted_by(&erring, MAIN);
    let fault = result.expect_err("an error refuses");
    assert_eq!(
        (fault.kind(), fault.sentence().to_string()),
        (Kind::Fault, "unread".to_owned())
    );
}
