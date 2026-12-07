use super::float;
use crate::text::Text;

/// Each row is a text and the value Python 3.9's `float` gave it, `None` where it raised `ValueError`.
#[test]
fn the_watchdog_reads_the_texts_python_s_float_reads() {
    let rows: [(&str, Option<f64>); 30] = [
        ("1500", Some(1500.0)),
        ("  2.5\t", Some(2.5)),
        (" 1_0.5 ", Some(10.5)),
        ("1__0", None),
        ("_1", None),
        ("1_", None),
        ("1e3", Some(1000.0)),
        ("1E-3", Some(0.001)),
        ("inf", Some(f64::INFINITY)),
        ("-Infinity", Some(f64::NEG_INFINITY)),
        ("\u{661}\u{662}", Some(12.0)),
        ("\u{a0}1\u{2003}", Some(1.0)),
        ("1.", Some(1.0)),
        (".5", Some(0.5)),
        (".", None),
        ("e5", None),
        ("1e", None),
        ("0x10", None),
        ("1\u{1c}", None),
        ("\u{1c}1", None),
        ("1_e3", None),
        ("1e_3", None),
        ("1e1_0", Some(1e10)),
        ("\u{660}.\u{665}", Some(0.5)),
        ("infinity", Some(f64::INFINITY)),
        ("infinit", None),
        ("1e500", Some(f64::INFINITY)),
        ("-0", Some(-0.0)),
        ("\u{1d7ce}", Some(0.0)),
        ("", None),
    ];
    for (text, wanted) in rows {
        let read = float(&Text::from(text));
        assert_eq!(read.map(f64::to_bits), wanted.map(f64::to_bits), "{text:?}");
    }
    for nan in ["nan", "+NaN"] {
        assert!(float(&Text::from(nan)).is_some_and(f64::is_nan), "{nan}");
    }
}
