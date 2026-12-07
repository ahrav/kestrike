use std::cell::RefCell;
use std::fs;
use std::sync::LazyLock;

use super::{Admitted, admit};
use crate::hit_gate::run_support::{
    Arranged, EPISODE, LARGE, address, as_object_mut, as_text, assert_prefix, assert_refusal,
    assert_samples, at, at_mut, client_named, escaped_path, integer_value, own_plan, parsed,
    printed_hits, recorded_records, stand_in, strata, text,
};
use crate::hit_gate::statistics::tests::granting;
use crate::hit_gate::test_support::{CANDIDATE, DIGEST, MAIN, SEED, document};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::python;
use crate::text::Text;

static RECORDED: LazyLock<Value> =
    LazyLock::new(|| parsed(include_str!("admission_recorded.json")));

fn recorded(name: &str) -> &'static Value {
    at(at(&RECORDED, "cases"), name)
}

type RunEdit<'a> = &'a dyn Fn(&mut Object, &Arranged);
type Arrange<'a> = &'a dyn Fn(&mut Arranged);

struct Setup<'a> {
    written: &'a str,
    id: &'a str,
    edit: Arrange<'a>,
    run: RunEdit<'a>,
    text: Option<&'a dyn Fn(&Arranged) -> String>,
    count: u64,
    lane: &'a crate::hit_gate::Lane<'a>,
}

const SETUP: Setup<'static> = Setup {
    written: MAIN,
    id: EPISODE,
    edit: &|_| {},
    run: &|_, _| {},
    text: None,
    count: 25_000,
    lane: &stand_in,
};

fn arranged(setup: &Setup<'_>) -> (Result<Admitted, Refusal>, Arranged) {
    arranged_in(Arranged::new(), setup)
}

fn arranged_in(mut run: Arranged, setup: &Setup<'_>) -> (Result<Admitted, Refusal>, Arranged) {
    let samples = match setup.text {
        Some(text) => text(&run),
        None => run.samples_text(200, text("none"), None, &[]),
    };
    let mut written = run.write_run(EPISODE, setup.written, &samples, setup.count, 1);
    (setup.edit)(&mut run);
    (setup.run)(&mut written, &run);
    let result = admit(
        setup.lane,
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
    assert_eq!(
        *at(recorded, "source"),
        integer_value(admitted.source()),
        "{name}"
    );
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
        Value::Array(vec![integer_value(slots), integer_value(source)]),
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
    checked(name, arranged(setup))
}

fn checked(
    name: &str,
    (result, run): (Result<Admitted, Refusal>, Arranged),
) -> Result<Admitted, Refusal> {
    let gate = recorded(name);
    match &result {
        Ok(admitted) => assert_admitted(admitted, gate, name),
        Err(refusal) => assert_refusal(refusal, gate, run.dir(), name),
    }
    result
}

fn role(name: &'static str, edit: impl Fn(&mut Value) + 'static) -> impl Fn(&mut Arranged) {
    move |run| run.edit_receipt(EPISODE, name, &edit)
}

fn first_case(hardware: &mut Value) -> &mut Object {
    let Value::Array(cases) = at_mut(hardware, "cases") else {
        panic!("the section holds its cases");
    };
    as_object_mut(&mut cases[0])
}

fn mapping(name: &'static str, key: &'static str, value: Value) -> impl Fn(&mut Arranged) {
    role(name, move |hardware| {
        let case = first_case(hardware);
        as_object_mut(
            case.get_mut("mappings")
                .expect("the case holds its mappings"),
        )
        .insert(key, value.clone());
    })
}

fn inputs(name: &'static str, value: Value) -> impl Fn(&mut Arranged) {
    role(name, move |hardware| {
        let case = first_case(hardware);
        as_object_mut(case.get_mut("inputs").expect("the case holds its inputs"))
            .insert("KESTRIKE_PEER", value.clone());
    })
}

fn set(name: &'static str, key: &'static str, value: Value) -> impl Fn(&mut Arranged) {
    role(name, move |hardware| {
        as_object_mut(hardware).insert(key, value.clone())
    })
}

fn extra_receipt(run: &Arranged, name: &str, edit: impl FnOnce(&mut Object)) -> Value {
    copied_receipt(run, "owner", name, edit)
}

fn copied_receipt(run: &Arranged, from: &str, name: &str, edit: impl FnOnce(&mut Object)) -> Value {
    let receipt =
        parsed(&fs::read_to_string(run.receipt_path(EPISODE, from)).expect("the receipt reads"));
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
    let lent = admitted.samples().to_vec();
    assert_eq!(admitted.into_samples(), lent);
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
    let no_text = inputs("owner", integer_value(7));
    let rows: [(&str, Setup<'_>); 13] = [
        (
            "uncredited",
            Setup {
                written: CANDIDATE,
                ..SETUP
            },
        ),
        ("another episode", Setup { id: "r1", ..SETUP }),
        (
            "another build environment",
            Setup {
                edit: &build,
                ..SETUP
            },
        ),
        (
            "no host instance",
            Setup {
                edit: &host,
                ..SETUP
            },
        ),
        (
            "a malformed volume",
            Setup {
                edit: &volume,
                ..SETUP
            },
        ),
        (
            "another mappings digest at the end",
            Setup {
                edit: &after,
                ..SETUP
            },
        ),
        (
            "no ENI address",
            Setup {
                edit: &no_address,
                ..SETUP
            },
        ),
        (
            "no bound volume",
            Setup {
                edit: &unbound,
                ..SETUP
            },
        ),
        (
            "a shared host",
            Setup {
                edit: &shared_host,
                ..SETUP
            },
        ),
        (
            "a shared ENI address",
            Setup {
                edit: &shared_address,
                ..SETUP
            },
        ),
        (
            "a client routed elsewhere",
            Setup {
                edit: &routed,
                ..SETUP
            },
        ),
        (
            "an owner listing two peers",
            Setup {
                edit: &two,
                ..SETUP
            },
        ),
        (
            "a peer that is no text",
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
    let absent = |written: &mut Object, run: &Arranged| {
        let path = run.dir().join("absent");
        receipts(written).insert(0, text(path.to_str().expect("the scratch path is UTF-8")));
    };
    let number_path =
        |written: &mut Object, _: &Arranged| written.insert("receipts", parsed("[3]"));
    let surrogate =
        |written: &mut Object, _: &Arranged| written.insert("receipts", parsed(r#"["\ud800"]"#));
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
    let garbled = |run: &mut Arranged| {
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
        run: &|written, _| written.insert("receipts", text("\0\0")),
        ..SETUP
    });
    let name = "receipts_are_iterated_whatever_their_kind/a text";
    let own = "receipt '\\x00' is unreadable: file name contained an unexpected NUL byte";
    assert_prefix(
        &result.expect_err(name),
        recorded(name),
        run.dir(),
        "is unreadable: ",
        own,
        name,
    );
    let keyed = |written: &mut Object, _: &Arranged| {
        let mut object = Object::new();
        for path in receipts(written).iter() {
            object.insert(Text::from(as_text(path)), integer_value(1));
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
            &|written, _| written.insert("receipts", integer_value(3)),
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
    let other = |run: &mut Arranged| {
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
    let one_key = |written: &mut Object, run: &Arranged| {
        let truth = extra_receipt(run, "true", |hardware| {
            hardware.insert("role", Value::Bool(true));
            hardware.insert("host", parsed("{}"));
        });
        let float = extra_receipt(run, "float", |hardware| {
            hardware.insert("role", parsed("1.0"))
        });
        receipts(written).extend([truth, float]);
        run.edit_receipt(EPISODE, "owner", |hardware| {
            as_object_mut(hardware).insert("role", integer_value(1));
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
    assert_eq!(admitted.identity()[1].0, integer_value(1));
    let later = |written: &mut Object, run: &Arranged| {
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
    let owner_only = |written: &mut Object, _: &Arranged| receipts(written).truncate(1);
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

fn roles_edit(role: &'static str, ids: Value) -> impl Fn(&mut Arranged) {
    move |run| {
        let roles = at_mut(at_mut(run.q_mut(), "interface"), "roles");
        as_object_mut(roles).insert(role, ids.clone());
    }
}

/// The gate matches a cell in a role's ids as a list element, a substring, or an object key.
#[test]
fn the_client_is_the_first_role_that_holds_the_cell() {
    let cell = at(at(&document(), "qualification"), "cell").clone();
    let mut keyed = Object::new();
    keyed.insert(Text::from(as_text(&cell)), integer_value(1));
    let none = roles_edit("client", parsed(r#"["other"]"#));
    let owner_text = roles_edit("owner", text("x"));
    let client_text = roles_edit("client", cell.clone());
    let as_text_ids = |run: &mut Arranged| {
        owner_text(run);
        client_text(run);
    };
    let owner_object = roles_edit("owner", parsed("{}"));
    let client_object = roles_edit("client", Value::Object(keyed));
    let as_object_ids = |run: &mut Arranged| {
        owner_object(run);
        client_object(run);
    };
    let owner_number = roles_edit("owner", integer_value(3));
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
            Some(
                "the role at place 0 of qualification.interface.roles holds a value in which no \
                 cell can be sought: 3",
            ),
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
    let cell_of = |value: &'static str| {
        move |run: &mut Arranged| as_object_mut(run.q_mut()).insert("cell", parsed(value))
    };
    let (cell_number, cell_list) = (cell_of("3"), cell_of("[1]"));
    let client_three = roles_edit("client", parsed("[3]"));
    let in_text = [&owner_text as Arrange<'_>, &cell_number];
    let in_object = [&owner_object as Arrange<'_>, &cell_list];
    let as_key = [&owner_object as Arrange<'_>, &client_three, &cell_number];
    let (in_text, in_object, as_key) = (both(&in_text), both(&in_object), both(&as_key));
    let rows: [(&str, Arrange<'_>, Kind, &str); 3] = [
        (
            "a number sought in a text",
            &in_text,
            Kind::Fault,
            "the role at place 0 of qualification.interface.roles holds a text, in which the cell \
             is sought, and the cell is no text: 3",
        ),
        (
            "a list sought in an object",
            &in_object,
            Kind::Fault,
            "the role at place 0 of qualification.interface.roles holds an object, in which the \
             cell is sought as a key, and the cell is no key: list",
        ),
        (
            "a number sought as a key",
            &as_key,
            Kind::Refused,
            "the client receipt ran no hit-gate cell",
        ),
    ];
    for (name, edit, kind, sentence) in rows {
        let name = format!("the_client_is_the_first_role_that_holds_the_cell/{name}");
        let refusal = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(
            (refusal.kind(), refusal.sentence().to_string()),
            (kind, sentence.to_owned()),
            "{name}"
        );
    }
}

#[test]
fn a_manifest_that_lacks_a_key_is_a_fault() {
    for key in ["interface", "build_environment", "profile", "cell"] {
        let drop = move |run: &mut Arranged| {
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
    let other = |run: &mut Arranged| as_object_mut(run.q_mut()).insert("profile", text("other"));
    let platforms = |run: &mut Arranged| {
        as_object_mut(&mut run.document).remove("platforms");
    };
    let listed = |run: &mut Arranged| run.document = Value::Array(Vec::new());
    let number = |run: &mut Arranged| {
        as_object_mut(&mut run.document).insert("qualification", integer_value(3))
    };
    let interface =
        |run: &mut Arranged| as_object_mut(run.q_mut()).insert("interface", parsed("[]"));
    let no_roles = |run: &mut Arranged| {
        as_object_mut(at_mut(run.q_mut(), "interface")).remove("roles");
    };
    let roles = |run: &mut Arranged| {
        as_object_mut(at_mut(run.q_mut(), "interface")).insert("roles", parsed("[]"))
    };
    let rows: [(&str, Arrange<'_>, &str); 7] = [
        (
            "an interface that is a list",
            &interface,
            "qualification.interface is no object: list",
        ),
        (
            "an interface with no roles",
            &no_roles,
            "qualification.interface.roles is missing",
        ),
        (
            "roles that are a list",
            &roles,
            "qualification.interface.roles is no object: list",
        ),
        (
            "another profile",
            &other,
            "the manifest's profiles hold no profile of qualification.profile",
        ),
        ("platforms", &platforms, "the manifest.platforms is missing"),
        (
            "a manifest that is a list",
            &listed,
            "the manifest is no object: list",
        ),
        (
            "a qualification that is a number",
            &number,
            "qualification is no object: 3",
        ),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("a_manifest_that_lacks_a_key_is_a_fault/{name}");
        let fault = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(
            (fault.kind(), fault.sentence().to_string()),
            (Kind::Fault, sentence.to_owned()),
            "{name}"
        );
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
            "receipt 0.hardware.cases[1] is no object: str",
        ),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("a_case_or_an_observed_entry_that_is_no_object_is_a_fault/{name}");
        let fault = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
    let empty = set("owner", "cases", parsed("{}"));
    refused_as(
        "a_case_or_an_observed_entry_that_is_no_object_is_a_fault/owner cases an empty object",
        &Setup {
            edit: &empty,
            ..SETUP
        },
        "run r0 role owner records no ENI address",
    );
}

/// `admit` accepts an integer of 64 ones in `previous` because its text consists of 64 lowercase hex
/// digits. The admitted run retains the integer in `previous`.
#[test]
fn an_integer_predecessor_of_64_digits_is_admitted() {
    let ones = parsed(&"1".repeat(64));
    let samples = |run: &Arranged| run.samples_text(200, ones.clone(), None, &[]);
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

fn standby(run: &Arranged, volume: Value) -> Value {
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
        let arrange = move |written: &mut Object, run: &Arranged| {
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
    for (order, sentence) in [
        (
            ["owner", "client", "standby"],
            "run r0 role owner lists peers ['x'], not the one client '10.0.1.7'",
        ),
        (
            ["standby", "client", "owner"],
            "run r0's client routes to '10.0.1.5', not role standby's address '10.0.1.9'",
        ),
    ] {
        let arrange = move |written: &mut Object, run: &Arranged| {
            run.edit_receipt(EPISODE, "owner", |hardware| {
                let case = first_case(hardware);
                as_object_mut(case.get_mut("inputs").expect("the case holds inputs"))
                    .insert("KESTRIKE_PEER", text("x"));
            });
            let third = standby(run, text("vol-2"));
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
        assert_eq!(
            result.expect_err(sentence).sentence().to_string(),
            sentence,
            "{order:?}"
        );
    }
}

fn admitted_by(
    lane: &crate::hit_gate::Lane<'_>,
    written: &str,
) -> (Result<Admitted, Refusal>, Arranged) {
    arranged(&Setup {
        written,
        lane,
        ..SETUP
    })
}

#[test]
fn the_lane_judges_the_manifests_rows_and_the_decoded_receipts() {
    type Asked = (Value, Text, Value, Vec<Value>, Text, Text);
    let asked: RefCell<Vec<Asked>> = RefCell::new(Vec::new());
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        asked.borrow_mut().push((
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
    let mut calls = asked.take();
    assert_eq!(calls.len(), 1, "the lane is asked once");
    let (platforms, name, profile, receipts, digest, revision) =
        calls.pop().expect("the lane was asked");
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
    let reasons = std::cell::Cell::new(0_u32);
    let lane = |_: &Value, _: &Text, _: &Value, _: &[Value], _: &Text, _: &Text| {
        reasons.set(reasons.get() + 1);
        match reasons.get() {
            1 => Ok(vec![Text::from("first"), Text::from("second")]),
            _ => Ok(Vec::new()),
        }
    };
    let (result, _) = admitted_by(&lane, MAIN);
    assert_eq!(
        result.expect_err("a reason refuses").sentence().to_string(),
        "run r0 is uncredited: first"
    );
    assert_eq!(reasons.get(), 1, "the lane is asked once");
    let errors = std::cell::Cell::new(0_u32);
    let erring = |_: &Value, _: &Text, _: &Value, _: &[Value], _: &Text, _: &Text| {
        errors.set(errors.get() + 1);
        match errors.get() {
            1 => Err(Text::from("unread")),
            _ => Ok(Vec::new()),
        }
    };
    let (result, _) = admitted_by(&erring, MAIN);
    let fault = result.expect_err("an error refuses");
    assert_eq!(
        (fault.kind(), fault.sentence().to_string()),
        (Kind::Fault, "unread".to_owned())
    );
    assert_eq!(errors.get(), 1, "the lane is asked once");
}

fn both<'a>(edits: &'a [Arrange<'a>]) -> impl Fn(&mut Arranged) + 'a {
    move |run| {
        for edit in edits {
            edit(run);
        }
    }
}

fn second_case(name: &'static str, edit: impl Fn(&mut Object) + 'static) -> impl Fn(&mut Arranged) {
    role(name, move |hardware| {
        let mut case = first_case(hardware).clone();
        edit(&mut case);
        let Value::Array(cases) = at_mut(hardware, "cases") else {
            panic!("the section holds its cases");
        };
        cases.push(Value::Object(case));
    })
}

fn of<'a>(case: &'a mut Object, key: &str) -> &'a mut Object {
    as_object_mut(case.get_mut(key).expect("the case holds the member"))
}

fn refused_as(name: &str, setup: &Setup<'_>, sentence: &str) {
    let refusal = check(name, setup).expect_err(name);
    assert_eq!(refusal.sentence().to_string(), sentence, "{name}");
}

#[test]
fn one_section_of_another_episode_refuses_the_run() {
    let owner = set("owner", "episode", text("r9"));
    refused_as(
        "one_section_of_another_episode_refuses_the_run",
        &Setup {
            edit: &owner,
            ..SETUP
        },
        "run r0 ran in another episode",
    );
}

fn another_build() -> impl Fn(&mut Arranged) {
    set(
        "client",
        "build_environment",
        parsed(r#"{"CARGO_PROFILE_DEV_OPT_LEVEL": "1"}"#),
    )
}

fn another_samples_file(run: &mut Arranged) {
    fs::write(run.dir().join(format!("{EPISODE}.samples")), "[]\n").expect("the file is written");
}

#[test]
fn the_first_rule_broken_is_the_refusal() {
    let build = another_build();
    let no_host = set("owner", "host", parsed("{}"));
    let shared_host = set("client", "host", parsed(r#"{"instance": "i-owner"}"#));
    let shared_address = mapping("client", "address", text(address("owner")));
    let no_cell = roles_edit("client", parsed(r#"["other"]"#));
    let other_file = another_samples_file;
    let client_address = mapping("client", "address", text(""));
    let owner_address = mapping("owner", "address", text(""));
    let owner_volume = mapping("owner", "volume", text(""));
    let unbound = mapping("owner", "volume", Value::Null);
    let stray = inputs("client", text("10.0.1.9"));
    let owner_list = inputs("owner", text("x"));
    let samples_first = [&build as Arrange<'_>, &other_file];
    let build_first = [&build as Arrange<'_>, &no_host];
    let sections = [&client_address as Arrange<'_>, &owner_address];
    let host_first = [&no_host as Arrange<'_>, &owner_volume];
    let volume_first = [&unbound as Arrange<'_>, &shared_host];
    let hosts = [&shared_host as Arrange<'_>, &shared_address];
    let addresses = [&shared_address as Arrange<'_>, &stray];
    let peers = [&stray as Arrange<'_>, &owner_list];
    let (samples_first, build_first, sections, host_first) = (
        both(&samples_first),
        both(&build_first),
        both(&sections),
        both(&host_first),
    );
    let (volume_first, hosts, addresses, peers) = (
        both(&volume_first),
        both(&hosts),
        both(&addresses),
        both(&peers),
    );
    let rows: [(&str, Setup<'_>, &str); 10] = [
        (
            "uncredited before another episode",
            Setup {
                written: CANDIDATE,
                id: "r1",
                ..SETUP
            },
            "run r1 is uncredited: receipts name ['bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb']",
        ),
        (
            "another episode before no role that holds the cell",
            Setup {
                id: "r1",
                edit: &no_cell,
                ..SETUP
            },
            "run r1 ran in another episode",
        ),
        (
            "the samples before the build environment",
            Setup {
                edit: &samples_first,
                ..SETUP
            },
            "samples file '{dir}/r0.samples' is not the one the cell printed",
        ),
        (
            "the build environment before a role",
            Setup {
                edit: &build_first,
                ..SETUP
            },
            "run r0 built under another environment than the qualification declares",
        ),
        (
            "the roles in the order of their sections",
            Setup {
                edit: &sections,
                ..SETUP
            },
            "run r0 role owner records no ENI address",
        ),
        (
            "a role's host before its volume",
            Setup {
                edit: &host_first,
                ..SETUP
            },
            "run r0 role owner records no host instance",
        ),
        (
            "no bound volume before a shared host",
            Setup {
                edit: &volume_first,
                ..SETUP
            },
            "run r0 role owner records no bound volume",
        ),
        (
            "a shared host before a shared address",
            Setup {
                edit: &hosts,
                ..SETUP
            },
            "run r0's roles share the host 'i-owner'; the gate measures a remote client",
        ),
        (
            "a shared address before a stray peer",
            Setup {
                edit: &addresses,
                ..SETUP
            },
            "run r0's roles share the ENI address '10.0.1.5'; the gate measures a remote client",
        ),
        (
            "a stray peer before the owner's list",
            Setup {
                edit: &peers,
                ..SETUP
            },
            "run r0's client routes to '10.0.1.9', not role owner's address '10.0.1.5'",
        ),
    ];
    for (name, setup, sentence) in rows {
        let name = format!("the_first_rule_broken_is_the_refusal/{name}");
        let (result, run) = arranged(&setup);
        let refusal = result.expect_err(&name);
        assert_refusal(&refusal, recorded(&name), run.dir(), &name);
        assert_eq!(
            crate::hit_gate::run_support::sentence(&refusal, run.dir()),
            sentence,
            "{name}"
        );
    }
}

/// Ids that are text match the cell as a substring.
#[test]
fn the_first_of_two_roles_that_hold_the_cell_is_the_client() {
    let cell = at(at(&document(), "qualification"), "cell").clone();
    let two = roles_edit("owner", Value::Array(vec![cell.clone()]));
    refused_as(
        "the_client_is_the_first_role_that_holds_the_cell/two roles hold it",
        &Setup {
            edit: &two,
            ..SETUP
        },
        "the client receipt ran no hit-gate cell",
    );
    let owner = roles_edit("owner", text("x"));
    let within = roles_edit("client", text(&format!("<{}>", as_text(&cell))));
    let edits = [&owner as Arrange<'_>, &within];
    let edit = both(&edits);
    check(
        "the_client_is_the_first_role_that_holds_the_cell/a text that holds more",
        &Setup {
            edit: &edit,
            ..SETUP
        },
    )
    .expect("a text that holds the cell names the client");
}

#[test]
fn every_case_of_a_section_is_read() {
    let address = second_case("owner", |case| {
        of(case, "mappings").insert("address", text("10.0.1.6"))
    });
    let volume = second_case("owner", |case| {
        of(case, "mappings").insert("volume", Value::Null)
    });
    let peer = second_case("owner", |case| {
        of(case, "inputs").insert("KESTRIKE_PEER", text("10.0.1.8"))
    });
    let after = second_case("owner", |case| {
        case.insert("mappings_after", text(&"e".repeat(64)))
    });
    let rows: [(&str, Arrange<'_>, &str); 4] = [
        (
            "another address",
            &address,
            "run r0 role owner records no ENI address",
        ),
        (
            "an unbound volume",
            &volume,
            "run r0 role owner records no bound volume",
        ),
        (
            "another peer",
            &peer,
            "run r0 role owner lists peers ['10.0.1.8'], not the one client '10.0.1.7'",
        ),
        (
            "another digest at the end",
            &after,
            "run r0 role owner's mappings file has another digest at its case's end than before it, or none",
        ),
    ];
    for (name, edit, sentence) in rows {
        refused_as(
            &format!("every_case_of_a_section_is_read/{name}"),
            &Setup { edit, ..SETUP },
            sentence,
        );
    }
    let same = second_case("owner", |_| {});
    let admitted = check(
        "every_case_of_a_section_is_read/the same again",
        &Setup {
            edit: &same,
            ..SETUP
        },
    )
    .expect("two equal cases are admitted");
    let owner = admitted
        .identity_of(&text("owner"))
        .expect("the identity holds the owner");
    assert_eq!(*at(owner, "volumes"), parsed(r#"["vol-1", "vol-1"]"#));
}

#[test]
fn a_mappings_digest_is_64_hex_digits() {
    let sentence = "run r0 role owner's mappings file has another digest at its case's end than before it, or none";
    let upper = role("owner", |hardware| {
        let case = first_case(hardware);
        of(case, "mappings").insert("sha256", text(&"A".repeat(64)));
        case.insert("mappings_after", text(&"A".repeat(64)));
    });
    let absent = role("owner", |hardware| {
        of(first_case(hardware), "mappings").remove("sha256");
    });
    for (name, edit) in [("uppercase", &upper as Arrange<'_>), ("absent", &absent)] {
        refused_as(
            &format!("a_mappings_digest_is_64_hex_digits/{name}"),
            &Setup { edit, ..SETUP },
            sentence,
        );
    }
}

#[test]
fn a_run_of_no_receipt_is_uncredited() {
    let none = |written: &mut Object, _: &Arranged| written.insert("receipts", parsed("[]"));
    refused_as(
        "a_run_of_no_receipt_is_uncredited",
        &Setup {
            run: &none,
            ..SETUP
        },
        "run r0 is uncredited: receipts name []",
    );
}

#[test]
fn an_owner_peer_is_trimmed_as_python_strips() {
    let wide = inputs("owner", text("\u{a0}10.0.1.7\u{3000}"));
    check(
        "an_owner_peer_is_trimmed_as_python_strips/wide spaces",
        &Setup {
            edit: &wide,
            ..SETUP
        },
    )
    .expect("the trimmed peer is the client");
    let twice = inputs("owner", text("10.0.1.7,10.0.1.7"));
    refused_as(
        "an_owner_peer_is_trimmed_as_python_strips/two entries of one address",
        &Setup {
            edit: &twice,
            ..SETUP
        },
        "run r0 role owner lists peers ['10.0.1.7', '10.0.1.7'], not the one client '10.0.1.7'",
    );
}

#[test]
fn the_shared_value_named_is_the_least() {
    let four = |written: &mut Object, run: &Arranged| {
        run.edit_receipt(EPISODE, "client", |hardware| {
            as_object_mut(hardware).insert("host", parsed(r#"{"instance": "i-owner"}"#));
        });
        for name in ["s1", "s2"] {
            let extra = extra_receipt(run, name, |hardware| {
                hardware.insert("role", text(name));
                hardware.insert("host", parsed(r#"{"instance": "i-a"}"#));
            });
            receipts(written).push(extra);
        }
    };
    refused_as(
        "the_shared_value_named_is_the_least",
        &Setup {
            run: &four,
            ..SETUP
        },
        "run r0's roles share the host 'i-a'; the gate measures a remote client",
    );
}

#[test]
fn a_host_instance_is_a_text_that_is_not_empty() {
    let rows = [
        ("an empty text", r#"{"instance": ""}"#),
        ("a number", r#"{"instance": 7}"#),
        ("a host of zero", "0"),
    ];
    for (name, host) in rows {
        let edit = set("owner", "host", parsed(host));
        refused_as(
            &format!("a_host_instance_is_a_text_that_is_not_empty/{name}"),
            &Setup {
                edit: &edit,
                ..SETUP
            },
            "run r0 role owner records no host instance",
        );
    }
}

fn routes(peers: &'static [Option<&'static str>]) -> impl Fn(&mut Arranged) {
    role("client", move |hardware| {
        for peer in peers {
            let mut case = first_case(hardware).clone();
            match peer {
                Some(peer) => of(&mut case, "inputs").insert("KESTRIKE_PEER", text(peer)),
                None => {
                    case.remove("inputs");
                    case.insert("observed", parsed("[]"));
                    case.insert("id", text("another"));
                }
            }
            let Value::Array(cases) = at_mut(hardware, "cases") else {
                panic!("the section holds its cases");
            };
            cases.push(Value::Object(case));
        }
    })
}

#[test]
fn every_peer_of_the_client_is_held_to_the_route() {
    let strays = routes(&[Some("10.9.9.1"), Some("10.9.9.2")]);
    refused_as(
        "every_peer_of_the_client_is_held_to_the_route/the first stray is named",
        &Setup {
            edit: &strays,
            ..SETUP
        },
        "run r0's client routes to '10.9.9.1', not role owner's address '10.0.1.5'",
    );
    let absent = routes(&[None]);
    refused_as(
        "every_peer_of_the_client_is_held_to_the_route/a case of no inputs",
        &Setup {
            edit: &absent,
            ..SETUP
        },
        "run r0's client routes to None, not role owner's address '10.0.1.5'",
    );
}

const RECORDS_NAME: &str = " has the name of the gate's own record in a cell's identity";

fn refused_name(result: Result<Admitted, Refusal>, id: &str, name: &str) {
    let refusal = result.expect_err(name);
    assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        format!("run {id} role {name}{RECORDS_NAME}")
    );
}

/// The recorded row's `identity` holds the role's hardware under `toolchain`, and its `stated`
/// holds the refusal `admit` returns for that role.
#[test]
fn a_role_named_toolchain_or_dependencies_is_refused_and_another_name_is_admitted() {
    for name in ["toolchain", "dependencies"] {
        let (result, _) = arranged(&Setup {
            edit: &set("owner", "role", text(name)),
            ..SETUP
        });
        refused_name(result, "r0", name);
    }
    let row = recorded("a_role_named_toolchain_takes_the_toolchains_entry");
    assert_eq!(
        as_text(at(at(row, "stated"), "refused")),
        format!("run r0 role toolchain{RECORDS_NAME}")
    );
    let Value::Array(entries) = at(row, "identity") else {
        panic!("the recorded identity is a list");
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0],
        parsed(
            r#"["toolchain", {"instance": "i-owner", "functions": [["0000:00:1o.0"]],
                "volumes": ["vol-1"], "address": "10.0.1.5"}]"#
        )
    );
    let (result, _) = arranged(&Setup {
        edit: &set("owner", "role", text("standby")),
        ..SETUP
    });
    let admitted = result.expect("a role named standby is admitted");
    let keys: Vec<&Value> = admitted.identity().iter().map(|(key, _)| key).collect();
    assert_eq!(
        keys,
        [&text("toolchain"), &text("standby"), &text("client")]
    );
    assert_eq!(
        admitted.identity_of(&text("toolchain")),
        Some(&parsed(r#"{"rustc": "1", "cargo": "1"}"#))
    );
    let standby = admitted
        .identity_of(&text("standby"))
        .expect("the identity holds the role");
    assert_eq!(*at(standby, "instance"), text("i-owner"));
}

#[test]
fn a_second_receipts_role_of_either_name_is_refused_and_another_name_is_admitted() {
    let under = |name: &str| {
        let mut run = Arranged::new();
        client_named(&mut run.document, name);
        arranged_in(run, &SETUP).0
    };
    for name in ["toolchain", "dependencies"] {
        refused_name(under(name), "r0", name);
    }
    let admitted = under("driver").expect("a client named driver is admitted");
    let keys: Vec<&Value> = admitted.identity().iter().map(|(key, _)| key).collect();
    assert_eq!(keys, [&text("toolchain"), &text("owner"), &text("driver")]);
}

#[test]
fn a_roles_name_is_refused_behind_the_lane_and_the_keying_and_ahead_of_the_episode() {
    let named = set("owner", "role", text("toolchain"));
    let (result, _) = arranged(&Setup {
        written: CANDIDATE,
        edit: &named,
        ..SETUP
    });
    let refusal = result.expect_err("the lane's reason comes first");
    assert_eq!(
        refusal.sentence().to_string(),
        format!("run r0 is uncredited: receipts name ['{CANDIDATE}']")
    );
    let unkeyed = set("client", "role", parsed("[]"));
    let both = |run: &mut Arranged| {
        named(run);
        unkeyed(run);
    };
    let (result, _) = arranged(&Setup {
        edit: &both,
        ..SETUP
    });
    let refusal = result.expect_err("the keying's fault comes first");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        "receipt 1.hardware.role is no key: list"
    );
    let (result, _) = arranged(&Setup {
        id: "r1",
        edit: &named,
        ..SETUP
    });
    refused_name(result, "r1", "toolchain");
    let (result, _) = arranged(&Setup {
        id: "r1",
        edit: &set("owner", "role", text("standby")),
        ..SETUP
    });
    let refusal = result.expect_err("the episode's test stands behind the name's");
    assert_eq!(
        refusal.sentence().to_string(),
        "run r1 ran in another episode"
    );
}

#[test]
fn each_arm_of_a_roles_hardware_rules_is_read() {
    let digest = "run r0 role owner's mappings file has another digest at its case's end than before it, or none";
    let number = mapping("owner", "volume", integer_value(7));
    let none = role("owner", |hardware| {
        first_case(hardware).remove("mappings");
    });
    let null = role("owner", |hardware| {
        first_case(hardware).insert("mappings", Value::Null)
    });
    let rows: [(&str, Arrange<'_>, &str); 3] = [
        (
            "a volume that is a number",
            &number,
            "run r0 role owner records a malformed volume [7]",
        ),
        ("no mappings", &none, digest),
        ("mappings that are null", &null, digest),
    ];
    for (name, edit, sentence) in rows {
        refused_as(
            &format!("each_arm_of_a_roles_hardware_rules_is_read/{name}"),
            &Setup { edit, ..SETUP },
            sentence,
        );
    }
}

#[test]
fn a_truthy_member_that_is_no_object_is_a_fault() {
    let host = set("owner", "host", text("x"));
    let mappings = role("owner", |hardware| {
        first_case(hardware).insert("mappings", parsed("[1]"))
    });
    let inputs = role("owner", |hardware| {
        first_case(hardware).insert("inputs", text("x"))
    });
    let rows: [(&str, Arrange<'_>, &str); 3] = [
        ("host", &host, "receipt 0.hardware.host is no object: str"),
        (
            "mappings",
            &mappings,
            "receipt 0.hardware.cases[0].mappings is no object: list",
        ),
        (
            "inputs",
            &inputs,
            "receipt 0.hardware.cases[0].inputs is no object: str",
        ),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("a_truthy_member_that_is_no_object_is_a_fault/{name}");
        let fault = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

#[test]
fn a_digest_predecessor_is_admitted() {
    let digest = text(&"ab".repeat(32));
    let samples = |run: &Arranged| run.samples_text(200, digest.clone(), None, &[]);
    let admitted = check(
        "a_digest_predecessor_is_admitted",
        &Setup {
            text: Some(&samples),
            ..SETUP
        },
    )
    .expect("the run is admitted");
    assert_eq!(*admitted.previous(), digest);
}

#[test]
fn a_build_environment_is_compared_as_python_compares_objects() {
    let two = r#"{"CARGO_PROFILE_DEV_OPT_LEVEL": "3", "RUSTFLAGS": "-C debuginfo=0"}"#;
    let turned = r#"{"RUSTFLAGS": "-C debuginfo=0", "CARGO_PROFILE_DEV_OPT_LEVEL": "3"}"#;
    let declared =
        |run: &mut Arranged| as_object_mut(run.q_mut()).insert("build_environment", parsed(two));
    let reordered = set("client", "build_environment", parsed(turned));
    let edits = [&declared as Arrange<'_>, &reordered];
    let edit = both(&edits);
    check(
        "a_build_environment_is_compared_as_python_compares_objects/the same members in another order",
        &Setup {
            edit: &edit,
            ..SETUP
        },
    )
    .expect("the order of the members is no difference");
    let more = set("client", "build_environment", parsed(two));
    refused_as(
        "a_build_environment_is_compared_as_python_compares_objects/a member more",
        &Setup {
            edit: &more,
            ..SETUP
        },
        "run r0 built under another environment than the qualification declares",
    );
}

#[test]
fn the_stand_in_lane_sorts_the_revisions_it_names() {
    let case = "the_stand_in_lane_sorts_the_revisions_it_names";
    let two = set("owner", "revision", text(CANDIDATE));
    refused_as(
        &format!("{case}/two revisions"),
        &Setup {
            edit: &two,
            ..SETUP
        },
        &format!("run r0 is uncredited: receipts name ['{MAIN}', '{CANDIDATE}']"),
    );
    let list = set("owner", "revision", parsed("[1]"));
    let number = set("owner", "revision", integer_value(1));
    let rows: [(&str, Arrange<'_>, &str); 2] = [
        (
            "a revision that is no key",
            &list,
            "a receipt's revision is no key",
        ),
        (
            "revisions that do not sort",
            &number,
            "the receipts' revisions do not sort",
        ),
    ];
    for (name, edit, sentence) in rows {
        let name = format!("{case}/{name}");
        let fault = check(&name, &Setup { edit, ..SETUP }).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

fn credit(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Ok(Vec::new())
}

#[test]
fn a_receipt_or_its_hardware_that_is_no_object_is_a_fault() {
    let rows = [
        (
            "a receipt that is a list",
            "[1]",
            "receipt 0 is no object: list",
        ),
        (
            "no hardware",
            r#"{"other": 1}"#,
            "receipt 0.hardware is missing",
        ),
        (
            "hardware that is a text",
            r#"{"hardware": "x"}"#,
            "receipt 0.hardware is no object: str",
        ),
    ];
    for (name, written, sentence) in rows {
        let edit = move |run: &mut Arranged| {
            fs::write(run.receipt_path(EPISODE, "owner"), written).expect("the receipt is written");
        };
        let name = format!("a_receipt_or_its_hardware_that_is_no_object_is_a_fault/{name}");
        let setup = Setup {
            edit: &edit,
            lane: &credit,
            ..SETUP
        };
        let fault = check(&name, &setup).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

#[test]
fn the_first_of_two_broken_rules_of_the_admission_is_the_refusal() {
    let case = "the_first_rule_broken_is_the_refusal";
    let absent = |written: &mut Object, run: &Arranged| {
        let path = run.dir().join("absent");
        receipts(written)[1] = text(path.to_str().expect("the scratch path is UTF-8"));
    };
    let garbled = |run: &mut Arranged| {
        fs::write(run.receipt_path(EPISODE, "owner"), "not json").expect("the receipt is written");
    };
    let (result, run) = arranged(&Setup {
        edit: &garbled,
        run: &absent,
        ..SETUP
    });
    let name =
        format!("{case}/an earlier receipt that is no JSON before a later one that is absent");
    let own = "receipt {dir}/r0.owner.json is not JSON: expected a value at byte 0";
    assert_prefix(
        &result.expect_err(&name),
        recorded(&name),
        run.dir(),
        "is not JSON: ",
        own,
        &name,
    );
    let (result, run) = arranged(&Setup {
        written: CANDIDATE,
        run: &absent,
        ..SETUP
    });
    let name = format!("{case}/an unreadable receipt before the lane");
    let own = "receipt '{dir}/absent' is unreadable: No such file or directory";
    assert_prefix(
        &result.expect_err(&name),
        recorded(&name),
        run.dir(),
        "is unreadable: ",
        own,
        &name,
    );
    let after = role("owner", |hardware| {
        first_case(hardware).insert("mappings_after", text(&"e".repeat(64)));
    });
    let volume = mapping("owner", "volume", text(""));
    let owner_address = mapping("owner", "address", text(""));
    let unbound = mapping("owner", "volume", Value::Null);
    let client_address = mapping("client", "address", text(""));
    let volume_first = [&volume as Arrange<'_>, &after];
    let digest_first = [&after as Arrange<'_>, &owner_address];
    let later_role = [&unbound as Arrange<'_>, &client_address];
    let (volume_first, digest_first, later_role) =
        (both(&volume_first), both(&digest_first), both(&later_role));
    let rows: [(&str, Arrange<'_>, &str); 3] = [
        (
            "a role's volume before its digest",
            &volume_first,
            "run r0 role owner records a malformed volume ['']",
        ),
        (
            "a role's digest before its address",
            &digest_first,
            "run r0 role owner's mappings file has another digest at its case's end than before it, or none",
        ),
        (
            "a later role's address before an earlier role's bound volume",
            &later_role,
            "run r0 role client records no ENI address",
        ),
    ];
    for (name, edit, sentence) in rows {
        refused_as(
            &format!("{case}/{name}"),
            &Setup { edit, ..SETUP },
            sentence,
        );
    }
    let volume_late = two_cases(|case, later| {
        case.insert("mappings_after", text(&"e".repeat(64)));
        of(later, "mappings").insert("volume", text(""));
    });
    let digest_late = two_cases(|case, later| {
        later.insert("mappings_after", text(&"e".repeat(64)));
        of(case, "mappings").insert("address", text(""));
    });
    let rows: [(&str, Arrange<'_>, &str); 2] = [
        (
            "a later case's volume before an earlier case's digest",
            &volume_late,
            "run r0 role owner records a malformed volume ['vol-1', '']",
        ),
        (
            "a later case's digest before an earlier case's address",
            &digest_late,
            "run r0 role owner's mappings file has another digest at its case's end than before it, or none",
        ),
    ];
    for (name, edit, sentence) in rows {
        refused_as(
            &format!("{case}/{name}"),
            &Setup { edit, ..SETUP },
            sentence,
        );
    }
    let no_key = set("owner", "role", parsed("[1]"));
    refused_as(
        &format!("{case}/uncredited before a role that is no key"),
        &Setup {
            written: CANDIDATE,
            edit: &no_key,
            ..SETUP
        },
        &format!("run r0 is uncredited: receipts name ['{CANDIDATE}']"),
    );
}

fn two_cases(edit: impl Fn(&mut Object, &mut Object) + 'static) -> impl Fn(&mut Arranged) {
    role("owner", move |hardware| {
        let first = first_case(hardware);
        let mut later = first.clone();
        edit(first, &mut later);
        let Value::Array(cases) = at_mut(hardware, "cases") else {
            panic!("the section holds its cases");
        };
        cases.push(Value::Object(later));
    })
}

#[test]
fn a_receipt_past_the_read_limit_is_refused_before_the_lane_is_asked() {
    let calls = std::cell::Cell::new(0_u32);
    let counting = |_: &Value, _: &Text, _: &Value, _: &[Value], _: &Text, _: &Text| {
        calls.set(calls.get() + 1);
        Ok(Vec::new())
    };
    let sparse = |written: &mut Object, run: &Arranged| {
        let path = run.dir().join("big");
        let file = fs::File::create(&path).expect("the file is made");
        crate::hit_gate::test_support::sparse(&file, crate::hit_gate::READ_LIMIT + 1);
        receipts(written)[0] = text(path.to_str().expect("the scratch path is UTF-8"));
    };
    let name = "a_receipt_that_cannot_be_read_or_is_no_json_is_refused/a file past the read limit";
    let setup = Setup {
        run: &sparse,
        lane: &counting,
        ..SETUP
    };
    let refusal = check(name, &setup).expect_err(name);
    assert!(
        refusal
            .sentence()
            .to_string()
            .ends_with("/big' exceeds 1073741824 bytes"),
        "{refusal}"
    );
    assert_eq!(calls.get(), 0, "the lane is not asked");
    arranged(&Setup {
        lane: &counting,
        ..SETUP
    })
    .0
    .expect("the receipts as written are admitted");
    assert_eq!(calls.get(), 1, "with both receipts read the lane is asked");
}

fn moved_owner_receipt(written: &mut Object, run: &Arranged) {
    fs::rename(
        run.receipt_path(EPISODE, "owner"),
        run.dir().join("o\u{e9}.json"),
    )
    .expect("the file moves");
    receipts(written)[0] = escaped_path(run.dir(), "o", ".json");
}

#[test]
fn a_receipt_under_a_name_of_escaped_bytes_is_read() {
    check(
        "a_receipt_under_a_name_of_escaped_bytes_is_read",
        &Setup {
            run: &moved_owner_receipt,
            ..SETUP
        },
    )
    .expect("the escaped bytes name the receipt");
}

#[test]
fn a_plan_of_unequal_weights_and_its_own_slots_is_admitted() {
    let name = "a_plan_of_unequal_weights_and_its_own_slots_is_admitted";
    let records = recorded_records(at(recorded(name), "samples"));
    let weighted = |run: &Arranged| run.own_samples(&records);
    let plan = |run: &mut Arranged| own_plan(run.q_mut());
    let setup = Setup {
        edit: &plan,
        text: Some(&weighted),
        count: 5,
        ..SETUP
    };
    let admitted = check(name, &setup).expect("the weighted plan is admitted");
    assert_eq!((admitted.plan(), admitted.source()), ((7, 3), 3));
}

#[test]
fn samples_of_every_stratum_are_admitted() {
    let mixed = |run: &Arranged| strata(&run.samples_text(200, text("none"), None, &[]));
    let three = role("client", |hardware| {
        let Some(Value::Array(observed)) = first_case(hardware).get_mut("observed") else {
            panic!("the case holds its observed lines");
        };
        printed_hits(as_object_mut(&mut observed[0]), 25_000 - 3);
    });
    let setup = Setup {
        edit: &three,
        text: Some(&mixed),
        ..SETUP
    };
    let admitted =
        check("samples_of_every_stratum_are_admitted", &setup).expect("each stratum is admitted");
    let found: Vec<&str> = admitted.samples()[..4]
        .iter()
        .map(|sample| sample.stratum().name())
        .collect();
    assert_eq!(found, ["hit", "miss", "refused", "error"]);
}

#[test]
fn profiles_that_are_a_text_are_a_fault() {
    let edit = |run: &mut Arranged| {
        as_object_mut(run.q_mut()).insert("profile", integer_value(0));
        as_object_mut(&mut run.document).insert("profiles", text("abc"));
    };
    let name = "profiles_that_are_a_text_are_a_fault";
    let (result, _) = arranged(&Setup {
        edit: &edit,
        ..SETUP
    });
    let fault = result.expect_err(name);
    assert_eq!(
        (fault.kind(), fault.sentence().to_string()),
        (
            Kind::Fault,
            "the manifest's profiles is no object: str".to_owned()
        )
    );
    assert!(
        matches!(at(recorded(name), "samples"), Value::Object(_)),
        "the gate admits the run"
    );
}

fn superseded(written: &mut Object, run: &Arranged) {
    run.edit_receipt(EPISODE, "owner", |hardware| {
        as_object_mut(hardware).insert("revision", text(CANDIDATE));
    });
    let again = extra_receipt(run, "again", |hardware| {
        hardware.insert("revision", text(MAIN));
    });
    receipts(written).push(again);
}

#[test]
fn a_superseded_receipt_is_judged_by_the_lane() {
    refused_as(
        "a_superseded_receipt_is_judged_by_the_lane",
        &Setup {
            run: &superseded,
            ..SETUP
        },
        &format!("run r0 is uncredited: receipts name ['{MAIN}', '{CANDIDATE}']"),
    );
    let asked: RefCell<Vec<Vec<Value>>> = RefCell::new(Vec::new());
    let spy = |_: &Value, _: &Text, _: &Value, receipts: &[Value], _: &Text, _: &Text| {
        asked.borrow_mut().push(receipts.to_vec());
        Ok(Vec::new())
    };
    let (result, run) = arranged(&Setup {
        run: &superseded,
        lane: &spy,
        ..SETUP
    });
    result.expect("a lane that gives no reason credits the run");
    let calls = asked.take();
    assert_eq!(calls.len(), 1, "the lane is asked once");
    let files: Vec<Value> = ["owner", "client", "again"]
        .iter()
        .map(|role| {
            parsed(&fs::read_to_string(run.receipt_path(EPISODE, role)).expect("the receipt reads"))
        })
        .collect();
    assert_eq!(calls[0], files, "the lane judges every receipt in order");
}

#[test]
fn receipts_listed_client_first_are_checked_alike() {
    let case = "receipts_listed_client_first_are_checked_alike";
    let reordered = |written: &mut Object, _: &Arranged| receipts(written).reverse();
    let admitted = check(
        &format!("{case}/admitted"),
        &Setup {
            run: &reordered,
            ..SETUP
        },
    )
    .expect("the reordered receipts are admitted");
    let keys: Vec<&Value> = admitted.identity().iter().map(|(key, _)| key).collect();
    assert_eq!(
        keys,
        [&text("toolchain"), &text("client"), &text("owner")],
        "the identity follows the receipts"
    );
    let unbound = mapping("owner", "volume", Value::Null);
    let moved = mapping("owner", "address", text("10.0.1.6"));
    let listing = inputs("owner", text("x"));
    let episode = set("client", "episode", text("r9"));
    let rows: [(&str, Arrange<'_>, &str); 4] = [
        (
            "no bound volume",
            &unbound,
            "run r0 role owner records no bound volume",
        ),
        (
            "a client routed elsewhere",
            &moved,
            "run r0's client routes to '10.0.1.5', not role owner's address '10.0.1.6'",
        ),
        (
            "an owner listing another peer",
            &listing,
            "run r0 role owner lists peers ['x'], not the one client '10.0.1.7'",
        ),
        (
            "the client's section of another episode",
            &episode,
            "run r0 ran in another episode",
        ),
    ];
    for (name, edit, sentence) in rows {
        refused_as(
            &format!("{case}/{name}"),
            &Setup {
                edit,
                run: &reordered,
                ..SETUP
            },
            sentence,
        );
    }
}

#[test]
fn roles_past_two_to_the_53_are_distinct_keys() {
    let case = "roles_past_two_to_the_53_are_distinct_keys";
    let (integer, float) = (parsed("9007199254740993"), parsed("9007199254740992.0"));
    let neighbours = |written: &mut Object, run: &Arranged| {
        for (name, key) in [("int", &integer), ("float", &float)] {
            let added = extra_receipt(run, name, |hardware| {
                hardware.insert("role", key.clone());
                hardware.insert("host", parsed(r#"{"instance": "i-big"}"#));
            });
            receipts(written).push(added);
        }
    };
    refused_as(
        &format!("{case}/two neighbours share a host"),
        &Setup {
            run: &neighbours,
            ..SETUP
        },
        "run r0's roles share the host 'i-big'; the gate measures a remote client",
    );
    let owner = set("owner", "role", integer.clone());
    let admitted = check(
        &format!("{case}/an integer role is admitted"),
        &Setup {
            edit: &owner,
            ..SETUP
        },
    )
    .expect("an integer role is admitted");
    assert!(
        admitted.identity_of(&integer).is_some(),
        "the integer's entry"
    );
    assert!(
        admitted.identity_of(&float).is_none(),
        "the float beside the integer names no entry"
    );
}

#[test]
fn the_cell_case_is_sought_past_another_case() {
    let ahead = role("client", |hardware| {
        let first = first_case(hardware).clone();
        let mut other = Object::new();
        other.insert("id", text("another"));
        other.insert(
            "observed",
            parsed(r#"[{"name": "hit-gate", "detail": "x"}]"#),
        );
        for key in ["inputs", "mappings", "mappings_after"] {
            other.insert(
                key,
                first.get(key).expect("the case holds the member").clone(),
            );
        }
        let Value::Array(cases) = at_mut(hardware, "cases") else {
            panic!("the section holds its cases");
        };
        cases.insert(0, Value::Object(other));
    });
    check(
        "the_cell_case_is_sought_past_another_case",
        &Setup {
            edit: &ahead,
            ..SETUP
        },
    )
    .expect("the cell's case is admitted behind another case");
}

#[test]
fn a_run_of_another_declared_workload_is_admitted() {
    let own = |run: &Arranged| run.large_samples(LARGE);
    let admitted = check(
        "a_run_of_another_declared_workload_is_admitted",
        &Setup {
            text: Some(&own),
            run: &|written, _| written.insert("workload", text(LARGE)),
            ..SETUP
        },
    )
    .expect("the run is admitted under its own workload");
    assert_eq!(admitted.samples().len(), 25_000);
}

#[test]
fn a_fault_names_the_receipt_that_holds_the_section() {
    let later = |written: &mut Object, run: &Arranged| {
        let again = extra_receipt(run, "again", |hardware| {
            hardware.insert("host", text("x"));
        });
        receipts(written).push(again);
    };
    let fault = check(
        "a_fault_names_the_receipt_that_holds_the_section",
        &Setup {
            run: &later,
            ..SETUP
        },
    )
    .expect_err("a host that is a text");
    assert_eq!(
        fault.sentence().to_string(),
        "receipt 2.hardware.host is no object: str"
    );
}

/// The owner's ids are an object keyed by the text `3` and the client's ids a list that holds the
/// number 3. Only the client's ids match the numeric cell 3, so the gate binds the client's section.
#[test]
fn a_number_is_no_key_of_an_object_keyed_by_its_text() {
    let owner = roles_edit("owner", parsed(r#"{"3": 1}"#));
    let client = roles_edit("client", parsed("[3]"));
    let cell = |run: &mut Arranged| as_object_mut(run.q_mut()).insert("cell", integer_value(3));
    let case_id = role("client", |hardware| {
        first_case(hardware).insert("id", integer_value(3))
    });
    let edits = [&owner as Arrange<'_>, &client, &cell, &case_id];
    let edit = both(&edits);
    let name = "the_client_is_the_first_role_that_holds_the_cell/a number in a list behind an object \
                keyed by its text";
    let admitted = check(
        name,
        &Setup {
            edit: &edit,
            ..SETUP
        },
    )
    .expect("the client's section binds");
    assert_eq!(admitted.samples().len(), 25_000);
}

const LISTED: &str = r#""a\ud83d\ude00,\ud800b""#;
const SINGLE: &str = r#""a\ud83d\ude00\ud800b""#;
const TWO_ENTRIES: &str = "run r0 role owner lists peers ['a\u{1f600}', '\\ud800b'], not the one client \
                           'a\u{1f600},\\ud800b'";

fn one_text(value: &'static str) -> impl Fn(&mut Arranged) {
    let client = mapping("client", "address", parsed(value));
    let owner = inputs("owner", parsed(value));
    move |run| {
        client(run);
        owner(run);
    }
}

/// The client's address and the owner's peer are one text. With a comma in it the owner lists two
/// entries, so the gate refuses the run. A comma-free peer matches the client's full address.
#[test]
fn an_owner_peer_is_split_at_its_commas() {
    let case = "an_owner_peer_is_split_at_its_commas";
    let listed = one_text(LISTED);
    refused_as(
        &format!("{case}/the client's address with a comma"),
        &Setup {
            edit: &listed,
            ..SETUP
        },
        TWO_ENTRIES,
    );
    let single = one_text(SINGLE);
    let admitted = check(
        &format!("{case}/the client's address with no comma"),
        &Setup {
            edit: &single,
            ..SETUP
        },
    )
    .expect("a peer of one entry is the client");
    let client = admitted
        .identity_of(&text("client"))
        .expect("the identity holds the client");
    assert_eq!(*at(client, "address"), parsed(SINGLE));
    let four = inputs("owner", parsed(r#""\u00e9\ud83d\ude00, ,\ud800b,""#));
    refused_as(
        &format!("{case}/four entries, two of them empty"),
        &Setup {
            edit: &four,
            ..SETUP
        },
        "run r0 role owner lists peers ['\u{e9}\u{1f600}', '', '\\ud800b', ''], not the one client \
         '10.0.1.7'",
    );
    let empty = inputs("owner", text(""));
    refused_as(
        &format!("{case}/an empty peer"),
        &Setup {
            edit: &empty,
            ..SETUP
        },
        "run r0 role owner lists peers [''], not the one client '10.0.1.7'",
    );
}

/// The refusal of a peer of two entries takes one reservation for the samples, one for the weights
/// and one for each entry. Each reservation that fails is a fault that names its list.
#[test]
fn a_rejected_reservation_for_a_listed_peers_entries_is_a_fault() {
    let listed = one_text(LISTED);
    let setup = Setup {
        edit: &listed,
        ..SETUP
    };
    let outcome = |grants: usize| {
        let (result, _) = granting(grants, || arranged(&setup));
        let refusal = result.expect_err("the owner lists two entries");
        (refusal.kind(), refusal.sentence().to_string())
    };
    let entries = "the entries of a listed peer do not fit in memory";
    assert_eq!(
        outcome(0),
        (
            Kind::Fault,
            "the samples of a run do not fit in memory".to_owned()
        )
    );
    assert_eq!(
        outcome(1),
        (
            Kind::Fault,
            "the run's workload's weights do not fit in memory".to_owned()
        )
    );
    assert_eq!(outcome(2), (Kind::Fault, entries.to_owned()));
    assert_eq!(outcome(3), (Kind::Fault, entries.to_owned()));
    assert_eq!(outcome(4), (Kind::Refused, TWO_ENTRIES.to_owned()));
}

/// A single-entry listing reserves its buffer once at the full listing
/// length, so the listing buffer holds the closing bracket's byte. To isolate the
/// listing buffer, the test subtracts the bytes requested by `push_range`, `strip`, and `repr`.
#[test]
fn the_listing_of_one_entry_asks_for_its_whole_length_once() {
    let peer = Text::from("x".repeat(62));
    let (entry, entry_bytes) = crate::heap::asked(|| {
        let mut entry = Text::new();
        entry.push_range(&peer, 0..62);
        entry.strip().repr()
    });
    let (listed, bytes) =
        crate::heap::asked(|| super::listing(&peer).expect("the listing fits in memory"));
    assert_eq!(listed, format!("[{entry}]"));
    assert_eq!(bytes - entry_bytes, listed.len());
}

const SHARED: &str = "run r0's roles share the host 'i-owner'; the gate measures a remote client";

/// A role keyed by the lone surrogate U+D800 and a role keyed by the six characters `\ud800` are two
/// roles, and so are the text `1` and the number 1. Each pair holds copies of one receipt, so the
/// two roles share a host.
#[test]
fn a_text_role_is_a_key_of_its_own() {
    let keys = "roles_are_keyed_as_a_dict_keys_them";
    let spelled = |written: &mut Object, run: &Arranged| {
        run.edit_receipt(EPISODE, "owner", |hardware| {
            as_object_mut(hardware).insert("role", parsed(r#""\ud800""#));
        });
        let copy = extra_receipt(run, "spelled", |hardware| {
            hardware.insert("role", text("\\ud800"));
        });
        receipts(written).push(copy);
    };
    refused_as(
        &format!("{keys}/a lone surrogate beside its ASCII spelling"),
        &Setup {
            run: &spelled,
            ..SETUP
        },
        SHARED,
    );
    let text_one = |written: &mut Object, run: &Arranged| {
        let truth = extra_receipt(run, "true", |hardware| {
            hardware.insert("role", Value::Bool(true));
            hardware.insert("host", parsed("{}"));
        });
        let one = extra_receipt(run, "text", |hardware| hardware.insert("role", text("1")));
        let float = extra_receipt(run, "float", |hardware| {
            hardware.insert("role", parsed("1.0"))
        });
        receipts(written).extend([truth, one, float]);
        run.edit_receipt(EPISODE, "owner", |hardware| {
            as_object_mut(hardware).insert("role", integer_value(1));
            as_object_mut(hardware).insert("host", parsed("{}"));
        });
    };
    refused_as(
        &format!("{keys}/the text 1 beside 1, true and 1.0"),
        &Setup {
            run: &text_one,
            ..SETUP
        },
        SHARED,
    );
}

/// The owner receipts precede both client receipts. Only the final client receipt holds the
/// dependencies `["last"]`. The second owner receipt leaves the client at place 1 among
/// the roles and at place 2 among the receipts. The final client receipt supplies the admitted run's
/// `dependencies`.
#[test]
fn a_repeated_role_keeps_its_place_among_the_roles() {
    let last = parsed(r#"["last"]"#);
    let repeated = |written: &mut Object, run: &Arranged| {
        let again = extra_receipt(run, "owner-again", |_| {});
        let copy = copied_receipt(run, "client", "client-again", |hardware| {
            hardware.insert("dependencies", last.clone());
        });
        let listed = receipts(written);
        let client = listed.pop().expect("the run lists the client's receipt");
        listed.extend([again, client, copy]);
    };
    let name = "a_repeated_role_keeps_its_place_among_the_roles";
    let admitted = check(
        name,
        &Setup {
            run: &repeated,
            ..SETUP
        },
    )
    .expect("the four receipts are admitted");
    let keys: Vec<&Value> = admitted.identity().iter().map(|(key, _)| key).collect();
    assert_eq!(keys, [&text("toolchain"), &text("owner"), &text("client")]);
    assert_eq!(*admitted.dependencies(), last);
}

#[test]
fn each_case_ends_at_its_own_starting_digest() {
    let case = "each_case_ends_at_its_own_starting_digest";
    let other = "c".repeat(64);
    assert_ne!(
        other,
        python::hexdigest(b"owner"),
        "the rows need a digest other than the first case's"
    );
    let (start, end) = (text(&other), text(&other));
    let own = second_case("owner", move |case| {
        of(case, "mappings").insert("sha256", start.clone());
        case.insert("mappings_after", end.clone());
    });
    let admitted = check(
        &format!("{case}/a second case of another digest"),
        &Setup {
            edit: &own,
            ..SETUP
        },
    )
    .expect("each case ends at its own starting digest");
    let owner = admitted
        .identity_of(&text("owner"))
        .expect("the identity holds the owner");
    assert_eq!(*at(owner, "volumes"), parsed(r#"["vol-1", "vol-1"]"#));
    let start = text(&other);
    let first = second_case("owner", move |case| {
        of(case, "mappings").insert("sha256", start.clone())
    });
    refused_as(
        &format!("{case}/a second case that ends at the first case's digest"),
        &Setup {
            edit: &first,
            ..SETUP
        },
        "run r0 role owner's mappings file has another digest at its case's end than before it, or none",
    );
}

#[test]
fn a_scratch_path_that_holds_a_double_quote_is_admitted_alike() {
    let build = another_build();
    let edits = [&build as Arrange<'_>, &another_samples_file];
    let samples_first = both(&edits);
    let rows: [(&str, Setup<'_>, bool); 3] = [
        (
            "a_run_whose_receipts_credit_and_bind_is_admitted",
            SETUP,
            true,
        ),
        (
            "a_receipt_under_a_name_of_escaped_bytes_is_read",
            Setup {
                run: &moved_owner_receipt,
                ..SETUP
            },
            true,
        ),
        (
            "the_first_rule_broken_is_the_refusal/the samples before the build environment",
            Setup {
                edit: &samples_first,
                ..SETUP
            },
            false,
        ),
    ];
    for (name, setup, admits) in rows {
        let (result, run) = arranged_in(Arranged::quoted(), &setup);
        assert!(
            run.dir().to_str().is_some_and(|dir| dir.contains('"')),
            "the run stands under the quoted directory"
        );
        assert_eq!(checked(name, (result, run)).is_ok(), admits, "{name}");
    }
}
