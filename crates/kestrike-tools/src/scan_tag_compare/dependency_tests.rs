//! Set expectations are sorted pairs, independent of the bit positions used to hold them.

use super::recorded_support::*;
use super::*;
use crate::json::Value;

fn pairs(v: &Value) -> Vec<(usize, usize)> {
    let pairs: Vec<_> = array(v)
        .iter()
        .map(|p| {
            let a = array(p);
            (
                num(&a[0]).try_into().unwrap(),
                num(&a[1]).try_into().unwrap(),
            )
        })
        .collect();
    assert!(pairs.windows(2).all(|p| p[0] < p[1]));
    pairs
}
fn dep(v: &Value) -> Dependency {
    union(
        &pairs(v)
            .into_iter()
            .map(|(i, b)| Dependency::byte(i, b).unwrap())
            .collect::<Vec<_>>(),
    )
}
fn deps(v: &Value) -> Vec<Dependency> {
    array(v).iter().map(dep).collect()
}

#[test]
fn union_keeps_each_contributing_byte() {
    assert_eq!(Dependency::byte(1, TAG_LEN), None);
    assert_eq!(Dependency::byte(INPUTS.len(), 15), None);
    assert_eq!(
        Dependency::byte(1, 15).unwrap().pairs().collect::<Vec<_>>(),
        [(1, 15)]
    );
    for r in rows("union", 5) {
        let a = array(r);
        assert_eq!(
            union(&deps(&a[0])).pairs().collect::<Vec<_>>(),
            pairs(&a[1])
        );
    }
}

#[test]
fn fixed_mask_bytes_end_the_dependency() {
    for r in rows("masked", 20) {
        let a = array(r);
        let Value::Integer(n) = &a[1] else {
            panic!("mask must be an integer")
        };
        let n = n.to_string();
        let mask = n
            .parse()
            .map(Mask::Immediate)
            .unwrap_or_else(|_| Mask::Pattern(n.parse().unwrap()));
        let result = masked(&deps(&a[0]), mask, num(&a[2]).try_into().unwrap());
        assert_eq!(
            result
                .iter()
                .map(|v| v.pairs().collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            array(&a[3]).iter().map(pairs).collect::<Vec<_>>(),
            "{r:?}"
        );
    }
}

#[test]
fn descriptions_group_consecutive_bytes_per_input() {
    for r in rows("describe", 7) {
        let a = array(r);
        assert_eq!(describe(dep(&a[0])), string(&a[1]));
    }
}

#[test]
fn machines_register_tables_and_input_bytes() {
    let t = field(&RECORD, "tables");
    for (key, n) in [
        ("CREDITED", CREDITED.into()),
        ("OFF", OFF.into()),
        ("REFUSED", REFUSED.into()),
        ("EM_X86_64", i128::from(EM_X86_64)),
        ("EM_AARCH64", EM_AARCH64.into()),
        ("TAG_LEN", TAG_LEN as i128),
    ] {
        assert_eq!(num(field(t, key)), n, "{key}");
    }
    let machines = field(t, "MACHINES");
    assert_eq!(object(machines).len(), MACHINES.len());
    for (em, name) in MACHINES {
        assert_eq!(string(field(machines, &em.to_string())), name);
    }
    for (key, list) in [
        ("INPUTS", INPUTS.as_slice()),
        ("X86_ARGS", &X86_ARGS),
        ("X86_CALL_ARGS", &X86_CALL_ARGS),
        ("X86_CLOBBERED", &X86_CLOBBERED),
        ("A64_ARGS", &A64_ARGS),
        ("A64_CALL_ARGS", &A64_CALL_ARGS),
        ("A64_CLOBBERED", &A64_CLOBBERED),
        ("A64_HALF_KEPT", &A64_HALF_KEPT),
    ] {
        assert_eq!(
            array(field(t, key)).iter().map(string).collect::<Vec<_>>(),
            list,
            "{key}"
        );
    }
    assert_eq!(FULL.pairs().collect::<Vec<_>>(), pairs(field(t, "FULL")));
    assert_eq!(NONE.pairs().collect::<Vec<_>>(), pairs(field(t, "NONE")));
    let widths = field(t, "A64_WIDTH");
    assert_eq!(object(widths).len(), A64_WIDTH.len());
    for (key, n) in A64_WIDTH {
        assert_eq!(num(field(widths, key)), n);
    }
    let lane = string(field(t, "A64_LANE")).replace(r"\d", &crate::python::DIGIT);
    assert_eq!(
        super::register::A64_LANE.as_str(),
        format!(r"\A(?:{lane})\z")
    );
    let aliases = object(field(t, "X86_ALIASES"));
    assert_eq!(X86_ALIASES.len(), aliases.len());
    for (key, v) in aliases.iter() {
        let a = array(v);
        assert_eq!(
            X86_ALIASES[key.to_str().unwrap()],
            (string(&a[0]).into(), num(&a[1]))
        );
    }
}
