use super::{CODESETS, Codec, Family, Handler, Unknown};
use crate::json::Text;
use crate::python::hexdigest;

fn codec(codeset: &str) -> Codec {
    Codec::named(codeset).unwrap_or_else(|unknown| panic!("the C library converts {}", unknown.0))
}

fn text(codes: &[u32]) -> Text {
    Text::from_code_points(codes.iter().copied()).expect("code points")
}

fn codes(text: &Text) -> Vec<u32> {
    text.code_points().collect()
}

fn encoded(codeset: &str, codes: &[u32], handler: Handler) -> String {
    match codec(codeset).encode(&text(codes), handler) {
        Ok(bytes) => bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
        Err(raised) => {
            assert_eq!(raised.class, "UnicodeEncodeError");
            raised.words.to_string()
        }
    }
}

fn encoded_by(codeset: &str, codes: &[u32]) -> String {
    encoded(codeset, codes, Handler::Strict)
}

#[test]
fn a_one_byte_codeset_decodes_each_byte_by_its_table() {
    let koi8 = codec("KOI8-R");
    assert_eq!(codes(&koi8.decode(b"r\xe9")), [0x72, 0x418]);
    assert_eq!(codes(&koi8.decode(b"r\xc3\xa9")), [0x72, 0x446, 0x2558]);
    assert_eq!(codes(&koi8.decode(b"\xc2")), [0x431]);
    // U+0418 stands below U+0446, so the name of the bytes 72 E9 orders first under KOI8-R and
    // second under UTF-8, where the byte E9 alone is U+DCE9.
    assert!(koi8.decode(b"r\xe9") < koi8.decode(b"r\xc3\xa9"));
    assert!(Codec::utf8().decode(b"r\xe9") > Codec::utf8().decode(b"r\xc3\xa9"));
    let latin = codec("ISO-8859-1");
    assert_eq!(codes(&latin.decode(b"r\xc3\xa9")), [0x72, 0xc3, 0xa9]);
    // The C library's CP1255 converter holds a Hebrew letter until it has read the next byte;
    // the table reads each byte with that letter flushed.
    assert_eq!(codes(&codec("CP1255").decode(b"\xe0")), [0x5d0]);
    let thai = codec("TIS-620");
    assert_eq!(codes(&thai.decode(b"\xa1")), [0xe01]);
}

/// Python 3.9.25 supplies the expected results. The two codecs differ on these mappings: the
/// bytes 0x80 to 0x9F of TIS-620, the byte 0x80 and U+20AC of GBK, the exchanged pairs of
/// GB18030, and the bytes 0x80 to 0x9F, 8F A2 B7 and U+FF5E of EUC-JP.
#[test]
fn a_name_reads_and_writes_by_python_s_codec_where_the_c_library_s_tables_differ() {
    let decoded: [(&str, &[u8], &[u32]); 6] = [
        ("TIS-620", b"\x80\x9f\xa1\xdb", &[0x80, 0x9f, 0xe01, 0xdcdb]),
        (
            "GBK",
            b"\x80a\x81\x80\xa7\x80\xd6\xd0\x80",
            &[0xdc80, 0x61, 0x4e90, 0xdca7, 0xdc80, 0x4e2d, 0xdc80],
        ),
        ("GBK", b"\xa2\xe3", &[0xdca2, 0xdce3]),
        (
            "GB18030",
            b"\xa8\xbc\x81\x35\xf4\x37\xa6\xd9\x84\x31\x82\x36\xd6\xd0",
            &[0xe7c7, 0x1e3f, 0xe78d, 0xfe10, 0x4e2d],
        ),
        (
            "EUC-JP",
            b"\x80\x85\x8f\xa2\xb7\xa4\xa2\x8e\xb1\x9f",
            &[0xdc80, 0xdc85, 0x7e, 0x3042, 0xff71, 0xdc9f],
        ),
        ("EUC-JP", b"\xa1\xc1", &[0x301c]),
    ];
    for (codeset, bytes, wanted) in decoded {
        assert_eq!(
            codes(&codec(codeset).decode(bytes)),
            wanted,
            "{codeset} {bytes:x?}"
        );
    }
    let encoded: [(&str, &[u32], &str); 7] = [
        ("TIS-620", &[0x80, 0x9f, 0xe01], "809fa1"),
        (
            "GBK",
            &[0x20ac],
            "'gbk' codec can't encode character '\\u20ac' in position 0: illegal multibyte sequence",
        ),
        ("GBK", &[0x4e2d], "d6d0"),
        (
            "GB18030",
            &[0x1e3f, 0xe7c7, 0xfe10, 0xe78d, 0x4e2d],
            "8135f437a8bc84318236a6d9d6d0",
        ),
        (
            "EUC-JP",
            &[0x85],
            "'euc_jp' codec can't encode character '\\x85' in position 0: illegal multibyte sequence",
        ),
        (
            "EUC-JP",
            &[0xff5e],
            "'euc_jp' codec can't encode character '\\uff5e' in position 0: illegal multibyte sequence",
        ),
        ("EUC-JP", &[0x7e, 0x3042], "7ea4a2"),
    ];
    for (codeset, codes, wanted) in encoded {
        assert_eq!(encoded_by(codeset, codes), wanted, "{codeset} {codes:x?}");
    }
}

/// Python 3.9.25's `sys.argv` under a locale of the codeset supplies the expected results: the
/// C library's own decoding, which composes a CP1255 letter with its point and keeps its
/// tables where Python's codec of the name differs.
#[test]
fn an_argument_reads_by_the_c_library_s_tables() {
    let rows: [(&str, &[u8], &[u32]); 8] = [
        ("CP1255", b"\xe0\xc7\x81", &[0xfb2e, 0xdc81]),
        ("CP1255", b"\xe0", &[0x5d0]),
        ("TIS-620", b"\x80\xa1", &[0xdc80, 0xe01]),
        ("GBK", b"\x80\xd6\xd0", &[0x20ac, 0x4e2d]),
        ("EUC-JP", b"\x85\x8f\xa2\xb7", &[0x85, 0xff5e]),
        ("GB18030", b"\xa8\xbc", &[0x1e3f]),
        ("GB2312", b"m\xc3\xa0", &[0x6d, 0xdcc3, 0xdca0]),
        ("KOI8-R", b"plain", &[0x70, 0x6c, 0x61, 0x69, 0x6e]),
    ];
    for (codeset, bytes, wanted) in rows {
        assert_eq!(
            codes(&codec(codeset).argument(bytes)),
            wanted,
            "{codeset} {bytes:x?}"
        );
    }
    // A name of the same CP1255 bytes keeps its two code points.
    assert_eq!(codes(&codec("CP1255").decode(b"\xe0\xc7")), [0x5d0, 0x5b7]);
}

#[test]
fn a_multi_byte_codeset_decodes_its_sequences_and_escapes_every_other_byte() {
    let gb = codec("GB2312");
    let rows: [(&[u8], &[u32]); 6] = [
        (
            b"plain.json",
            &[0x70, 0x6c, 0x61, 0x69, 0x6e, 0x2e, 0x6a, 0x73, 0x6f, 0x6e],
        ),
        (b"\xd6\xd0", &[0x4e2d]),
        (b"\xa3\xb4\xa3\xb0", &[0xff14, 0xff10]),
        (b"r\xe9", &[0x72, 0xdce9]),
        (b"m\xd6", &[0x6d, 0xdcd6]),
        (
            b"\xd6\xd0\xe9/x\xe9.txt",
            &[0x4e2d, 0xdce9, 0x2f, 0x78, 0xdce9, 0x2e, 0x74, 0x78, 0x74],
        ),
    ];
    for (bytes, decoded) in rows {
        assert_eq!(codes(&gb.decode(bytes)), decoded, "{bytes:?}");
        let back = gb.encode(&gb.decode(bytes), Handler::Escape);
        assert_eq!(back.ok().as_deref(), Some(bytes), "{bytes:?}");
    }
}

#[test]
fn every_byte_of_a_one_byte_codeset_encodes_back_to_itself() {
    let all: Vec<u8> = (0..=u8::MAX).collect();
    let one_byte = CODESETS
        .iter()
        .filter(|(_, _, family)| *family == Family::Charmap)
        .map(|(name, _, _)| *name);
    for name in one_byte.chain(["ISO-8859-1"]) {
        let codec = codec(name);
        let decoded = codec.decode(&all);
        assert_eq!(decoded.len(), 256, "{name}");
        assert_eq!(
            codes(&decoded)[..0x80],
            (0..0x80).collect::<Vec<u32>>(),
            "{name}"
        );
        let back = codec.encode(&decoded, Handler::Escape);
        assert_eq!(back.ok(), Some(all.clone()), "{name}");
    }
}

/// Each row holds what Python 3.9.25's codec of the same name gives the text under the handler.
#[test]
fn a_code_point_without_bytes_goes_to_the_handler_as_the_codec_groups_it() {
    const SNOWMAN: u32 = 0x2603;
    let mixed = [0x61, 0x20ac, 0x431, 0xe000, 0x62];
    let surrogates = [0x61, 0x62, 0xdce9, 0xdcff, 0x63, 0xd800];
    let escaped_first = [0x61, 0xdc80, SNOWMAN, 0x62];
    let escaped_last = [0x61, SNOWMAN, 0xdc80, 0x62];
    let every = [0x431, 0xe9, 0xdce9, 0x1f600];
    let rows: [(&str, &[u32], Handler, &str); 22] = [
        (
            "ISO-8859-1",
            &mixed,
            Handler::Strict,
            "'latin-1' codec can't encode characters in position 1-3: ordinal not in range(256)",
        ),
        (
            "ISO-8859-1",
            &surrogates,
            Handler::Strict,
            "'latin-1' codec can't encode characters in position 2-3: ordinal not in range(256)",
        ),
        (
            "ISO-8859-1",
            &[0x1f600, 0x78],
            Handler::Strict,
            "'latin-1' codec can't encode character '\\U0001f600' in position 0: ordinal not in range(256)",
        ),
        (
            "ISO-8859-1",
            &escaped_first,
            Handler::Escape,
            "'latin-1' codec can't encode character '\\u2603' in position 2: ordinal not in range(256)",
        ),
        (
            "ISO-8859-1",
            &escaped_last,
            Handler::Escape,
            "'latin-1' codec can't encode characters in position 1-2: ordinal not in range(256)",
        ),
        (
            "ISO-8859-1",
            &[0x61, 0xdc80, 0xdcff, 0x62],
            Handler::Escape,
            "6180ff62",
        ),
        (
            "ISO-8859-1",
            &every,
            Handler::Backslash,
            "5c7530343331e95c75646365395c553030303166363030",
        ),
        (
            "KOI8-R",
            &mixed,
            Handler::Strict,
            "'charmap' codec can't encode character '\\u20ac' in position 1: character maps to <undefined>",
        ),
        (
            "KOI8-R",
            &surrogates,
            Handler::Strict,
            "'charmap' codec can't encode characters in position 2-3: character maps to <undefined>",
        ),
        (
            "KOI8-R",
            &escaped_first,
            Handler::Escape,
            "'charmap' codec can't encode characters in position 1-2: character maps to <undefined>",
        ),
        (
            "KOI8-R",
            &escaped_last,
            Handler::Escape,
            "'charmap' codec can't encode characters in position 1-2: character maps to <undefined>",
        ),
        ("KOI8-R", &[0x431, 0xdce9], Handler::Escape, "c2e9"),
        (
            "KOI8-R",
            &every,
            Handler::Backslash,
            "c25c7865395c75646365395c553030303166363030",
        ),
        (
            "GB2312",
            &mixed,
            Handler::Strict,
            "'gb2312' codec can't encode character '\\u20ac' in position 1: illegal multibyte sequence",
        ),
        (
            "GB2312",
            &surrogates,
            Handler::Strict,
            "'gb2312' codec can't encode character '\\udce9' in position 2: illegal multibyte sequence",
        ),
        (
            "GB2312",
            &escaped_first,
            Handler::Escape,
            "'gb2312' codec can't encode character '\\u2603' in position 2: illegal multibyte sequence",
        ),
        (
            "GB2312",
            &escaped_last,
            Handler::Escape,
            "'gb2312' codec can't encode character '\\u2603' in position 1: illegal multibyte sequence",
        ),
        ("GB2312", &[0x4e2d, 0xe9], Handler::Strict, "d6d0a8a6"),
        (
            "GB2312",
            &every,
            Handler::Backslash,
            "a7d2a8a65c75646365395c553030303166363030",
        ),
        (
            "UTF-8",
            &surrogates,
            Handler::Strict,
            "'utf-8' codec can't encode characters in position 2-3: surrogates not allowed",
        ),
        (
            "UTF-8",
            &[0x61, 0xdc80, 0xd800, 0x62],
            Handler::Escape,
            "'utf-8' codec can't encode character '\\ud800' in position 2: surrogates not allowed",
        ),
        (
            "UTF-8",
            &every,
            Handler::Backslash,
            "d0b1c3a95c7564636539f09f9880",
        ),
    ];
    for (codeset, codes, handler, wanted) in rows {
        assert_eq!(
            encoded(codeset, codes, handler),
            wanted,
            "{codeset} {codes:x?} {handler:?}"
        );
    }
}

/// The C library emits zero bytes for the tag character U+E0041, and Python's strict GB2312
/// encoder raises `UnicodeEncodeError` for that character.
#[test]
fn a_code_point_the_c_library_converts_to_zero_bytes_is_refused() {
    assert_eq!(
        encoded("GB2312", &[0x61, 0xe0041], Handler::Strict),
        "'gb2312' codec can't encode character '\\U000e0041' in position 1: illegal multibyte sequence"
    );
}

#[test]
fn a_codec_names_its_stream_as_python_names_the_encoding() {
    let names = [
        ("UTF-8", "utf-8"),
        ("ISO-8859-1", "iso8859-1"),
        ("KOI8-R", "koi8-r"),
        ("GB2312", "gb2312"),
        ("PT154", "ptcp154"),
    ];
    for (codeset, stream) in names {
        assert_eq!(codec(codeset).stream(), stream, "{codeset}");
    }
    for (codeset, stream, _) in CODESETS {
        assert_eq!(codec(codeset).stream(), stream, "{codeset}");
    }
}

#[test]
fn a_codeset_outside_the_table_is_unknown() {
    for codeset in [
        "ARMSCII-8",
        "EUC-TW",
        "GEORGIAN-PS",
        "ANSI_X3.4-1968",
        "SHIFT_JIS",
        "",
    ] {
        let named = Codec::named(codeset).err();
        assert_eq!(named, Some(Unknown(codeset.to_owned())), "{codeset}");
    }
}

/// Python 3.9.25 on the recording host supplies each digest: SHA-256 over its `big5`,
/// `big5hkscs` and `euc_kr` codecs' results in the order [`read`] and [`written`] write them.
const TABLES: [(&str, &str, &str, usize); 3] = [
    (
        "BIG5",
        "67c328f22c4c15348662b30c2050c7e89a06df17df662e01113db7b121b229ba",
        "13a17e556b9e4cc695caab1d2558299a801ff90ffa6c26a241b8967c41ff8884",
        13706,
    ),
    (
        "BIG5-HKSCS",
        "008ca4f86a78cd9f8573beb2297376c1ab7f7be9fb8843c97e4406574b3330f9",
        "2636856096cc7cf58c1e69d13bb320d13051447246134c01dd9f7fce720f5548",
        18386,
    ),
    (
        "EUC-KR",
        "e280648719f52ac1026a3a10f6e1aaa73cf4d716a5d0ae5f0e8809d05a054be3",
        "ad52d8e7963c713e1ddb042f2d9275ea12560c3bb53586278e61a2375897d443",
        17048,
    ),
];

fn read(codec: &Codec, bytes: &[u8], out: &mut Vec<u8>) -> usize {
    let decoded = codec.decode(bytes);
    for code in decoded.code_points() {
        out.extend_from_slice(&code.to_le_bytes());
    }
    out.extend_from_slice(&[0xff; 4]);
    decoded.len()
}

fn written(codec: &Codec, code: u32, out: &mut Vec<u8>) -> bool {
    let bytes = codec
        .encode(&text(&[code]), Handler::Strict)
        .unwrap_or_default();
    out.push(u8::try_from(bytes.len()).expect("a code point takes at most eight bytes"));
    out.extend_from_slice(&bytes);
    !bytes.is_empty()
}

#[test]
fn big5_big5_hkscs_and_euc_kr_read_every_two_bytes_and_write_every_scalar_as_python_does() {
    for (codeset, decoding, encoding, held) in TABLES {
        let codec = codec(codeset);
        let mut out = Vec::new();
        for lead in 0x80..=u8::MAX {
            for trail in 0..=u8::MAX {
                read(&codec, &[lead, trail], &mut out);
            }
        }
        assert_eq!(hexdigest(&out), decoding, "{codeset}: every two bytes");
        out.clear();
        let scalars = (0x80..0x11_0000).filter(|code| char::from_u32(*code).is_some());
        let count = scalars
            .filter(|&code| written(&codec, code, &mut out))
            .count();
        assert_eq!(count, held, "{codeset}: the scalar values with bytes");
        assert_eq!(hexdigest(&out), encoding, "{codeset}: every scalar value");
    }
}

/// Python 3.9.25's `euc_kr` supplies the digest and the count: its results for the filler
/// followed by three letters of row 0xA4, each second byte from 0xA1 to 0xFE, 11,172 of which
/// are a syllable.
#[test]
fn euc_kr_reads_every_make_up_sequence_as_python_does() {
    let codec = codec("EUC-KR");
    let mut out = Vec::new();
    let mut syllables = 0;
    for initial in 0xa1..=0xfe_u8 {
        for vowel in 0xa1..=0xfe_u8 {
            for last in 0xa1..=0xfe_u8 {
                let sequence = [0xa4, 0xd4, 0xa4, initial, 0xa4, vowel, 0xa4, last];
                syllables += usize::from(read(&codec, &sequence, &mut out) == 1);
            }
        }
    }
    assert_eq!(syllables, 11172);
    assert_eq!(
        hexdigest(&out),
        "8ffded4633639d835fdaa82b8572aa4fd3047bff60a33ac29f84b1fb998b0b32"
    );
    for syllable in 0xac00..=0xd7a3 {
        let bytes = codec.encode(&text(&[syllable]), Handler::Strict);
        let back = bytes.map(|bytes| codes(&codec.decode(&bytes)));
        assert_eq!(back.ok(), Some(vec![syllable]), "U+{syllable:04X}");
    }
}

/// Python 3.9.25 supplies each row: the code points its codec decodes the bytes to with
/// `surrogateescape`, and the bytes or the error's words of its strict encoder.
#[test]
fn the_sequences_where_python_s_codec_departs_read_and_write_as_python_s() {
    let decoded: [(&str, &[u8], &[u32]); 19] = [
        ("BIG5", b"\xc7\xc9", &[0x431]),
        ("BIG5", b"q\x80", &[0x71, 0xdc80]),
        (
            "BIG5",
            b"\x80\x41\xa3\xe1\xa1\x45\xa4\x40\xff",
            &[0xdc80, 0x41, 0xdca3, 0x5be3, 0x45, 0x4e00, 0xdcff],
        ),
        (
            "BIG5",
            b"\xf9\xd6\xc8\x40\xa2\x41\xa1\xfe",
            &[0xdcf9, 0x7a8f, 0x40, 0xff0f, 0xff0f],
        ),
        (
            "BIG5-HKSCS",
            b"\x88\x62\x88\x64\x88\xa3\x88\xa5\x88\x66",
            &[0xca, 0x304, 0xca, 0x30c, 0xea, 0x304, 0xea, 0x30c, 0xca],
        ),
        (
            "BIG5-HKSCS",
            b"\x87\x7a\x87\x40\x80",
            &[0xdc87, 0x7a, 0x43f0, 0xdc80],
        ),
        (
            "BIG5-HKSCS",
            b"\xa1\xfe\xa2\x40\xa2\xcc\xa1\x5a",
            &[0xff0f, 0xff3c, 0x5341, 0x2574],
        ),
        ("EUC-KR", b"\xa4\xd4\xa4\xa1\xa4\xbf\xa4\xa2", &[0xac02]),
        (
            "EUC-KR",
            b"\xa4\xd4\xa4\xa1\xa4\xbf",
            &[0xdca4, 0xdcd4, 0xdca4, 0xdca1, 0x314f],
        ),
        (
            "EUC-KR",
            b"\xa4\xd4\xa4\xa1\xa4\xbf\xa4",
            &[0xdca4, 0xdcd4, 0xdca4, 0xdca1, 0x314f, 0xdca4],
        ),
        ("EUC-KR", b"\xa4\xd4x", &[0xdca4, 0xdcd4, 0x78]),
        ("EUC-KR", b"\xa4\xd4", &[0xdca4, 0xdcd4]),
        (
            "EUC-KR",
            b"\xa4\xd4\xa4\xa1\xa4\xbf\xa4\xd4\xb0\xa1",
            &[0xac00, 0xac00],
        ),
        (
            "EUC-KR",
            b"\xa2\xe8\x80\x9f\xb0\xa1",
            &[0xdca2, 0xdce8, 0xdc80, 0xdc9f, 0xac00],
        ),
        (
            "EUC-KR",
            b"\xa4\xd4\xb0\xa1\xa4\xbf\xa4\xa2",
            &[0xdca4, 0x8e48, 0xb7, 0xc5d8, 0xdca2],
        ),
        (
            "EUC-KR",
            b"\xa4\xd4\xa4\xa3\xa4\xbf\xa4\xa2",
            &[0xdca4, 0x6e21, 0xff04, 0xc5d8, 0xdca2],
        ),
        (
            "EUC-KR",
            b"\xa4\xd4\xa4\xa1\xa4\xd4\xa4\xa2\xb0",
            &[0xdca4, 0x6e21, 0xb7, 0x6e21, 0x2d0],
        ),
        (
            "EUC-KR",
            b"\xa4\xd4\xa4.json",
            &[0xdca4, 0x6e21, 0x2e, 0x6a, 0x73, 0x6f, 0x6e],
        ),
        ("EUC-KR", b"\xa4\xd4\xa4\xbe\xa4\xd3\xa4\xbe", &[0xd7a3]),
    ];
    for (codeset, bytes, wanted) in decoded {
        assert_eq!(
            codes(&codec(codeset).decode(bytes)),
            wanted,
            "{codeset} {bytes:x?}"
        );
    }
    let refused = |name: &str, shown: &str, at: usize| {
        format!(
            "'{name}' codec can't encode character '{shown}' in position {at}: illegal multibyte sequence"
        )
    };
    let encoded: [(&str, &[u32], String); 24] = [
        ("BIG5", &[0x431], "c7c9".to_owned()),
        ("BIG5", &[0x20ac], refused("big5", "\\u20ac", 0)),
        (
            "BIG5",
            &[0xff0f, 0xff3c, 0x2215],
            refused("big5", "\\u2215", 2),
        ),
        ("BIG5", &[0x80], refused("big5", "\\x80", 0)),
        (
            "BIG5",
            &[0x3041, 0x30f6, 0x2460, 0x247d, 0xa5],
            "c6a5c7b0c7e9c7fca244".to_owned(),
        ),
        ("BIG5", &[0xf6b1], refused("big5", "\\uf6b1", 0)),
        ("BIG5", &[0x4e2d], "a4a4".to_owned()),
        ("BIG5-HKSCS", &[0xca, 0x304], "8862".to_owned()),
        (
            "BIG5-HKSCS",
            &[0xca, 0x30c, 0xea, 0x304, 0xea, 0x30c],
            "886488a388a5".to_owned(),
        ),
        ("BIG5-HKSCS", &[0xca], "8866".to_owned()),
        ("BIG5-HKSCS", &[0xca, 0xca, 0x304], "88668862".to_owned()),
        ("BIG5-HKSCS", &[0x304], refused("big5hkscs", "\\u0304", 0)),
        ("BIG5-HKSCS", &[0x3875], refused("big5hkscs", "\\u3875", 0)),
        (
            "BIG5-HKSCS",
            &[0x2574, 0xffe3, 0x2cd],
            "a15aa1c3a1c5".to_owned(),
        ),
        (
            "BIG5-HKSCS",
            &[0x20a8a],
            refused("big5hkscs", "\\U00020a8a", 0),
        ),
        ("BIG5-HKSCS", &[0x2a3a9], "8940".to_owned()),
        (
            "BIG5-HKSCS",
            &[0xea, 0x301],
            refused("big5hkscs", "\\u0301", 1),
        ),
        ("EUC-KR", &[0xac02], "a4d4a4a1a4bfa4a2".to_owned()),
        (
            "EUC-KR",
            &[0xac00, 0xd7a3],
            "b0a1a4d4a4bea4d3a4be".to_owned(),
        ),
        ("EUC-KR", &[0x20a9], refused("euc_kr", "\\u20a9", 0)),
        ("EUC-KR", &[0x327e], refused("euc_kr", "\\u327e", 0)),
        ("EUC-KR", &[0x3164], "a4d4".to_owned()),
        ("EUC-KR", &[0x9f], refused("euc_kr", "\\x9f", 0)),
        ("EUC-KR", &[0x61, 0xd7a4], refused("euc_kr", "\\ud7a4", 1)),
    ];
    for (codeset, codes, wanted) in encoded {
        assert_eq!(encoded_by(codeset, codes), wanted, "{codeset} {codes:x?}");
    }
}

/// The recording of Python 3.9.25 under `hy_AM.armscii8`, `zh_TW.euctw` and `ka_GE.georgianps`
/// supplies the lines and the exit status 1; the thread's digits change from run to run.
#[test]
fn a_codeset_python_holds_no_codec_for_gives_the_interpreter_s_fatal_error() {
    for codeset in ["ARMSCII-8", "EUC-TW", "GEORGIAN-PS"] {
        let written = Unknown(codeset.to_owned()).startup().expect("the lines");
        let (head, tail) = written
            .split_once("\n\nCurrent thread 0x")
            .expect("the thread's line");
        assert!(head.starts_with("Python path configuration:\n  PYTHONHOME = (not set)\n"));
        let fatal = format!(
            "  ]\nFatal Python error: init_fs_encoding: failed to get the Python codec of the \
             filesystem encoding\nPython runtime state: core initialized\nLookupError: unknown \
             encoding: {codeset}"
        );
        assert!(head.ends_with(&fatal), "{head}");
        assert_eq!(head.lines().count(), 23, "{codeset}");
        let (digits, rest) = tail.split_at(16);
        assert!(digits.bytes().all(|digit| digit.is_ascii_hexdigit()));
        assert_eq!(rest, " (most recent call first):\n<no Python frame>\n");
    }
    assert_eq!(Unknown::EXIT, 1);
    for codeset in ["SHIFT_JIS", "BIG5", ""] {
        assert_eq!(Unknown(codeset.to_owned()).startup(), None, "{codeset}");
    }
}
