//! The validator decodes names and encodes paths and output with the codec of the process's
//! locale. When the tool root sets the codec, it does so once, before the first check. An unset
//! codec is UTF-8.
//!
//! [`decode`] reads a file name, a link's target or an environment value as Python 3.9's codec
//! of the codeset does: each sequence the codec holds becomes its code points and each other
//! byte from 0x80 up the surrogate U+DC00 plus the byte, Python's `surrogateescape`.
//! [`argument`] reads a word of the argument vector as the C library's `mbstowcs` does for the
//! interpreter, which follows the C library's tables where Python's codec differs. A [`Text`]
//! orders and compares by code point, so two names order by the code points the codec decodes
//! them to. [`encode`] writes a text back under one of Python's three handlers and gives Python
//! 3.9's `UnicodeEncodeError` when the handler refuses an unencodable run. [`Handler::Escape`]
//! writes the low bytes of a run consisting entirely of U+DC80 through U+DCFF.
//!
//! The validator implements UTF-8 and ISO-8859-1 directly. For a codeset of [`CODESETS`] it uses
//! the C library's `iconv`: a one-byte codeset as a table of its 256 bytes, read once when the
//! codec is built, and a multi-byte codeset by direct conversion. When `iconv` rejects a byte, the
//! decoder escapes it and resumes at the next byte.
//!
//! [`CODESETS`] lists the `iconv`-backed codesets that glibc 2.34 installs and Python 3.9.25 has
//! a codec for. On that C library, its tables equal those of Python's codec of the same name over
//! every byte of a one-byte codeset, and over every one-byte and two-byte sequence and the
//! encoding of every scalar value of a multi-byte codeset, with these exceptions:
//!
//! - `TIS-620`, `GBK`, `GB18030` and `EUC-JP`: [`Codec::named`] and [`Rule`] hold the mappings
//!   where Python's codec differs, and [`decode`] and [`encode`] follow Python's codec.
//! - `BIG5`, `BIG5-HKSCS` and `EUC-KR`: [`decode`] and [`encode`] follow Python's `big5`,
//!   `big5hkscs` and `euc_kr` codecs through [`Departures`], the two-byte sequences and code
//!   points where those codecs differ from the C library's tables. Python's codecs read a byte
//!   from 0x80 up as the lead byte of two; `big5hkscs` reads and writes four sequences as a
//!   letter with a combining mark; and `euc_kr` reads and writes a Hangul syllable outside
//!   KS X 1001 as the eight bytes of [`made_up`].
//!
//! [`Codec::named`] returns [`Unknown`] for every other codeset. For `ARMSCII-8`, `EUC-TW` and
//! `GEORGIAN-PS`, which Python 3.9 has no codec for, [`Unknown::startup`] gives the lines the
//! interpreter writes on startup failure.
//!
//! The validator's path resolver and its joins work on the encoded bytes. A codeset of
//! [`CODESETS`] keeps each of the bytes 0x00, 0x2E and 0x2F as one code point of its own, so a
//! path splits at the same slashes and has the same dot components as bytes and as text.

use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::chaos_contract::python_text::Raised;
use crate::json::Text;

/// How Python's codec of a codeset reports a code point it holds no bytes for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    /// One byte for each code point. An error names the run of code points the table lacks.
    Charmap,
    /// One to four bytes for each code point. An error names one code point.
    Multibyte,
}

/// Each codeset as `nl_langinfo(CODESET)` names it, with the name Python gives its codec, which
/// `sys.stdout.encoding` and a multi-byte codec's errors hold, and its family.
const CODESETS: [(&str, &str, Family); 25] = [
    ("BIG5", "big5", Family::Multibyte),
    ("BIG5-HKSCS", "big5hkscs", Family::Multibyte),
    ("CP1251", "cp1251", Family::Charmap),
    ("CP1255", "cp1255", Family::Charmap),
    ("EUC-JP", "euc_jp", Family::Multibyte),
    ("EUC-KR", "euc_kr", Family::Multibyte),
    ("GB18030", "gb18030", Family::Multibyte),
    ("GB2312", "gb2312", Family::Multibyte),
    ("GBK", "gbk", Family::Multibyte),
    ("ISO-8859-10", "iso8859-10", Family::Charmap),
    ("ISO-8859-13", "iso8859-13", Family::Charmap),
    ("ISO-8859-14", "iso8859-14", Family::Charmap),
    ("ISO-8859-15", "iso8859-15", Family::Charmap),
    ("ISO-8859-2", "iso8859-2", Family::Charmap),
    ("ISO-8859-3", "iso8859-3", Family::Charmap),
    ("ISO-8859-5", "iso8859-5", Family::Charmap),
    ("ISO-8859-6", "iso8859-6", Family::Charmap),
    ("ISO-8859-7", "iso8859-7", Family::Charmap),
    ("ISO-8859-8", "iso8859-8", Family::Charmap),
    ("ISO-8859-9", "iso8859-9", Family::Charmap),
    ("KOI8-R", "koi8-r", Family::Charmap),
    ("KOI8-T", "koi8-t", Family::Charmap),
    ("KOI8-U", "koi8-u", Family::Charmap),
    ("PT154", "ptcp154", Family::Charmap),
    ("TIS-620", "tis-620", Family::Charmap),
];

/// The codeset `iconv` reads and writes code points in: four bytes each, least significant first.
const WIDE: &CStr = c"UCS-4LE";

/// The handler Python applies to a code point the codec holds no bytes for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    /// The codec's `UnicodeEncodeError`.
    Strict,
    /// `surrogateescape`: U+DC80 to U+DCFF become the bytes 0x80 to 0xFF.
    Escape,
    /// `backslashreplace`: `\xNN`, `\uNNNN` or `\UNNNNNNNN`.
    Backslash,
}

/// `Unknown` holds the codeset name that [`Codec::named`] did not find in [`CODESETS`], or the
/// name of a row whose conversion `iconv_open` failed to open in either direction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unknown(pub String);

/// The codesets of the C library's locales that Python 3.9 reports as unknown encodings.
const CODECLESS: [&str; 3] = ["ARMSCII-8", "EUC-TW", "GEORGIAN-PS"];

/// What Python 3.9.25, started as `python3 -I -B` from its install under `/usr`, writes on
/// standard error ahead of the codeset's name when the locale's codeset has no codec.
const STARTUP: &str = "\
Python path configuration:
  PYTHONHOME = (not set)
  PYTHONPATH = (not set)
  program name = 'python3'
  isolated = 1
  environment = 0
  user site = 0
  import site = 1
  sys._base_executable = '/usr/bin/python3'
  sys.base_prefix = '/usr'
  sys.base_exec_prefix = '/usr'
  sys.platlibdir = 'lib64'
  sys.executable = '/usr/bin/python3'
  sys.prefix = '/usr'
  sys.exec_prefix = '/usr'
  sys.path = [
    '/usr/lib64/python39.zip',
    '/usr/lib64/python3.9',
    '/usr/lib64/python3.9/lib-dynload',
  ]
Fatal Python error: init_fs_encoding: failed to get the Python codec of the filesystem encoding
Python runtime state: core initialized
LookupError: unknown encoding: ";

impl Unknown {
    /// The exit status of the script's interpreter after it writes [`Unknown::startup`].
    pub const EXIT: u8 = 1;

    /// `startup` gives what the script's interpreter writes on standard error for a codeset of
    /// [`CODECLESS`] before it exits with [`Unknown::EXIT`]: its path configuration, the fatal
    /// error that names the codeset, and the calling thread's identifier as sixteen hexadecimal
    /// digits. It gives `None` for another codeset, which the tool root names in a line of its
    /// own.
    pub fn startup(&self) -> Option<String> {
        let codeset = self.0.as_str();
        CODECLESS.contains(&codeset).then(|| {
            // SAFETY: `pthread_self` takes no argument, reads no memory of the caller and
            // always succeeds.
            let thread = unsafe { libc::pthread_self() };
            // The C library's thread identifier is an unsigned long on glibc and a pointer on
            // musl; either reads as an address-sized integer.
            let thread = thread as usize;
            let tail = " (most recent call first):\n<no Python frame>\n";
            format!("{STARTUP}{codeset}\n\nCurrent thread 0x{thread:016x}{tail}")
        })
    }
}

/// How one [`Converter::convert`] call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// `iconv` converted the whole input reversibly, and the flush succeeded.
    Whole,
    /// `iconv` converted the whole input and counted a conversion it cannot reverse, or the
    /// flush failed.
    Substituted,
    /// `iconv` stopped at a byte of the input.
    Stopped,
}

/// `Converter` closes its `iconv` descriptor on drop.
struct Converter(libc::iconv_t);

// SAFETY: an `iconv` descriptor is bound to no thread. Each `Converter` of a [`Codec`] is reached
// through a `Mutex` alone, so one thread at a time calls `iconv` on it.
unsafe impl Send for Converter {}

impl Converter {
    /// `open` gives a descriptor that converts `from` to `to`, and `None` where `iconv_open`
    /// fails.
    fn open(to: &CStr, from: &CStr) -> Option<Self> {
        // SAFETY: both names are NUL-terminated and live through the call.
        let descriptor = unsafe { libc::iconv_open(to.as_ptr(), from.as_ptr()) };
        // `iconv_open` reports a failure as the all-ones pointer.
        (descriptor as usize != usize::MAX).then(|| Self(descriptor))
    }

    /// `convert` converts a prefix of `input` into `scratch`, which it grows as needed to hold
    /// four bytes for each input byte and sixteen more, and flushes pending bytes into it. It
    /// resets the descriptor and returns the number of input bytes consumed, the bytes written,
    /// and how the conversion ended.
    fn convert<'a>(&self, input: &[u8], scratch: &'a mut Vec<u8>) -> (usize, &'a [u8], Ended) {
        let room = input.len().saturating_mul(4).saturating_add(16);
        if scratch.len() < room {
            scratch.resize(room, 0);
        }
        let mut source = input.as_ptr().cast_mut().cast::<libc::c_char>();
        let mut left = input.len();
        let mut target = scratch.as_mut_ptr().cast::<libc::c_char>();
        let mut free = room;
        // SAFETY: `source` and `left` name the initialized bytes of `input`, which `iconv` reads
        // and does not write; `target` and `free` name the first `room` bytes of `scratch`. Both
        // outlive the calls, and `iconv` advances each pointer by at most its count. The second
        // call passes a null input, for which `iconv` writes the descriptor's pending output
        // within `free`; the third passes null for both, for which it resets the descriptor and
        // reads and writes no buffer. `self.0` is the open descriptor `open` stored.
        let (converted, flushed) = unsafe {
            let converted = libc::iconv(
                self.0,
                &raw mut source,
                &raw mut left,
                &raw mut target,
                &raw mut free,
            );
            let (none, zero) = (std::ptr::null_mut(), std::ptr::null_mut());
            let flushed = libc::iconv(self.0, none, zero, &raw mut target, &raw mut free);
            libc::iconv(self.0, none, zero, none, zero);
            (converted, flushed)
        };
        let ended = match (converted, flushed) {
            (usize::MAX, _) => Ended::Stopped,
            (0, 0) => Ended::Whole,
            _ => Ended::Substituted,
        };
        let written = room.saturating_sub(free);
        (input.len().saturating_sub(left), &scratch[..written], ended)
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: `open` stores only a descriptor `iconv_open` returned, and this is its one
        // close.
        unsafe {
            libc::iconv_close(self.0);
        }
    }
}

/// `escaped` is the code point `surrogateescape` decodes `byte` to: U+DC00 plus a byte from 0x80
/// up, and the byte's own code point below.
fn escaped(byte: u8) -> u32 {
    if byte < 0x80 {
        u32::from(byte)
    } else {
        0xDC00 | u32::from(byte)
    }
}

/// `wide` reads the code points `iconv` wrote as [`WIDE`].
fn wide(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|code| u32::from_le_bytes([code[0], code[1], code[2], code[3]]))
}

/// `streamed` decodes `bytes` through `converter`. Behind each byte `iconv` stops at, it appends
/// [`escaped`] of that byte and converts the rest from the initial state. One scratch buffer,
/// sized by the first call, serves every call.
fn streamed(converter: &Converter, bytes: &[u8]) -> Vec<u32> {
    let mut codes = Vec::with_capacity(bytes.len());
    let mut scratch = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (converted, output, ended) = converter.convert(rest, &mut scratch);
        codes.extend(wide(output));
        rest = &rest[converted.min(rest.len())..];
        let stopped = ended == Ended::Stopped || converted == 0;
        if let Some((&first, behind)) = rest.split_first().filter(|_| stopped) {
            codes.push(escaped(first));
            rest = behind;
        }
    }
    codes
}

/// The code points whose two-byte and four-byte forms the C library's GB18030 tables and Python
/// 3.9's exchange: the C library gives the first of a pair the two-byte form, and Python the
/// second.
const GB18030_PAIRS: [(u32, u32); 19] = [
    (0x1E3F, 0xE7C7),
    (0x9FB4, 0xE81E),
    (0x9FB5, 0xE826),
    (0x9FB6, 0xE82B),
    (0x9FB7, 0xE82C),
    (0x9FB8, 0xE832),
    (0x9FB9, 0xE843),
    (0x9FBA, 0xE854),
    (0x9FBB, 0xE864),
    (0xFE10, 0xE78D),
    (0xFE11, 0xE78F),
    (0xFE12, 0xE78E),
    (0xFE13, 0xE790),
    (0xFE14, 0xE791),
    (0xFE15, 0xE792),
    (0xFE16, 0xE793),
    (0xFE17, 0xE794),
    (0xFE18, 0xE795),
    (0xFE19, 0xE796),
];

fn exchanged(code: u32) -> u32 {
    GB18030_PAIRS
        .iter()
        .find_map(|&(first, second)| match code {
            _ if code == first => Some(second),
            _ if code == second => Some(first),
            _ => None,
        })
        .unwrap_or(code)
}

/// One run of two-byte sequences that Python's codec reads as consecutive code points from
/// `code` on, in the order [`place`] gives the sequences `first` to `last`. Where `written`
/// holds, Python's codec also writes each code point of the run as its sequence.
#[derive(Clone, Copy, Debug)]
struct Run {
    first: u16,
    last: u16,
    code: u32,
    written: bool,
}

const fn both(first: u16, last: u16, code: u32) -> Run {
    Run {
        first,
        last,
        code,
        written: true,
    }
}

const fn read(sequence: u16, code: u32) -> Run {
    Run {
        first: sequence,
        last: sequence,
        code,
        written: false,
    }
}

/// Where Python 3.9's codec of a two-byte codeset differs from the C library's tables of glibc
/// 2.34: `runs` holds the sequences Python reads by a table of its own, `rejected` the ranges of
/// sequences the C library decodes and Python rejects, and `unwritten` the code points the C
/// library writes as a sequence Python reads as another code point.
struct Departures {
    runs: &'static [Run],
    rejected: &'static [(u16, u16)],
    unwritten: &'static [u32],
}

/// Python's `big5` reads `A1 45` to `A2 47` by an older table and holds kana, Cyrillic and
/// circled digits from `C6 A1` to `C7 FC`; it rejects the euro sign's `A3 E1`, the C library's
/// private-use rows and the box-drawing extension from `F9 D6`.
static BIG5: Departures = Departures {
    runs: &[
        both(0xA145, 0xA145, 0x2022),
        both(0xA14E, 0xA14E, 0xFF64),
        both(0xA1C2, 0xA1C2, 0x203E),
        both(0xA1E3, 0xA1E3, 0x223C),
        both(0xA1F2, 0xA1F2, 0x2641),
        both(0xA1F3, 0xA1F3, 0x2609),
        both(0xA241, 0xA241, 0xFF0F),
        both(0xA242, 0xA242, 0xFF3C),
        both(0xA244, 0xA244, 0xA5),
        both(0xA246, 0xA247, 0xA2),
        both(0xC6A1, 0xC6A1, 0x30FE),
        both(0xC6A2, 0xC6A3, 0x309D),
        both(0xC6A4, 0xC6A4, 0x3005),
        both(0xC6A5, 0xC6F7, 0x3041),
        both(0xC6F8, 0xC7B0, 0x30A1),
        both(0xC7B1, 0xC7B2, 0x414),
        both(0xC7B3, 0xC7B3, 0x401),
        both(0xC7B4, 0xC7BA, 0x416),
        both(0xC7BB, 0xC7CD, 0x423),
        both(0xC7CE, 0xC7CE, 0x451),
        both(0xC7CF, 0xC7E8, 0x436),
        both(0xC7E9, 0xC7F2, 0x2460),
        both(0xC7F3, 0xC7FC, 0x2474),
    ],
    rejected: &[
        (0xA3E1, 0xA3E1),
        (0xC7FD, 0xC7FE),
        (0xC840, 0xC87E),
        (0xC8A1, 0xC8FE),
        (0xF9D6, 0xF9FE),
    ],
    unwritten: &[],
};

/// Python's `big5hkscs` holds seven sequences the C library rejects, three of which it also
/// writes, and rejects the HKSCS-2008 additions from `87 7A` to `87 DF`.
static BIG5_HKSCS: Departures = Departures {
    runs: &[
        both(0xA15A, 0xA15A, 0x2574),
        both(0xA1C3, 0xA1C3, 0xFFE3),
        both(0xA1C5, 0xA1C5, 0x2CD),
        read(0xA1FE, 0xFF0F),
        read(0xA240, 0xFF3C),
        read(0xA2CC, 0x5341),
        read(0xA2CE, 0x5345),
    ],
    rejected: &[(0x877A, 0x877E), (0x87A1, 0x87DF)],
    unwritten: &[],
};

/// Python's `euc_kr` rejects `A2 E8` on decoding and U+20A9 on encoding. The C library encodes
/// U+20A9 as the sequence of U+FFE6.
static EUC_KR: Departures = Departures {
    runs: &[],
    rejected: &[(0xA2E8, 0xA2E8)],
    unwritten: &[0x20A9],
};

/// The sequences `big5hkscs` reads as a letter and a combining mark, and writes for the two.
const HKSCS_PAIRS: [(u16, u32, u32); 4] = [
    (0x8862, 0xCA, 0x304),
    (0x8864, 0xCA, 0x30C),
    (0x88A3, 0xEA, 0x304),
    (0x88A5, 0xEA, 0x30C),
];

/// The lead bytes of a syllable's make-up sequence in `euc_kr`: the Hangul filler of KS X 1001.
const FILLER: u16 = 0xA4D4;

/// The second byte of the KS X 1001 letter of each initial consonant, in Unicode's order.
const INITIALS: [u8; 19] = [
    0xA1, 0xA2, 0xA4, 0xA7, 0xA8, 0xA9, 0xB1, 0xB2, 0xB3, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xBB,
    0xBC, 0xBD, 0xBE,
];

/// The second byte of the KS X 1001 letter of each final consonant, in Unicode's order; the
/// first, a syllable with no final, is the filler's second byte.
const FINALS: [u8; 28] = [
    0xD4, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA9, 0xAA, 0xAB, 0xAC, 0xAD, 0xAE, 0xAF, 0xB0,
    0xB1, 0xB2, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE,
];

/// The second byte of the KS X 1001 letter of the first vowel; the 21 vowels follow in Unicode's
/// order.
const VOWEL: u8 = 0xBF;

/// The position of `sequence` in the order a [`Run`] counts its sequences by.
fn place(sequence: u16) -> Option<u32> {
    let [lead, trail] = sequence.to_be_bytes();
    let within = match trail {
        0x40..=0x7E => trail - 0x40,
        0xA1..=0xFE => trail - 0xA1 + 63,
        _ => return None,
    };
    Some(u32::from(lead) * 157 + u32::from(within))
}

/// `made_up` reads the last six bytes of a make-up sequence of KS X 1001:1998 Annex 3 as
/// Python's `euc_kr` does: the letters of an initial consonant, a vowel and a final consonant or
/// the filler, each behind the byte 0xA4. It returns the syllable, or `None` for an invalid
/// consonant or vowel. The caller checks the leading filler.
fn made_up(bytes: &[u8; 8]) -> Option<u32> {
    let [_, _, a, initial, b, vowel, c, last] = *bytes;
    if [a, b, c] != [0xA4; 3] {
        return None;
    }
    let at = |letters: &[u8], letter: u8| letters.iter().position(|&held| held == letter);
    let initial = at(&INITIALS, initial)?;
    let vowel = usize::from(vowel.checked_sub(VOWEL).filter(|vowel| *vowel < 21)?);
    let last = at(&FINALS, last)?;
    u32::try_from(initial * 588 + vowel * 28 + last)
        .ok()
        .map(|syllable| 0xAC00 + syllable)
}

/// `making_up` writes the make-up sequence of `syllable`, a code point from U+AC00 to U+D7A3.
fn making_up(syllable: u32) -> [u8; 8] {
    let index = usize::try_from(syllable.saturating_sub(0xAC00)).unwrap_or(0);
    let vowel = u8::try_from(index % 588 / 28).unwrap_or(0);
    [
        0xA4,
        0xD4,
        0xA4,
        INITIALS[index / 588 % 19],
        0xA4,
        VOWEL + vowel,
        0xA4,
        FINALS[index % 28],
    ]
}

/// `Rule` identifies differences between Python 3.9's multi-byte codecs and the C library's
/// tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// The C library's tables.
    Plain,
    /// Python rejects the bytes 0x80 to 0x8D and 0x90 to 0x9F and the code points U+0080 to
    /// U+009F, decodes the bytes 8F A2 B7 as U+007E, and holds no bytes for U+FF5E.
    EucJp,
    /// Python rejects the byte 0x80 where a character starts and holds no bytes for U+20AC.
    Gbk,
    /// Python exchanges the code points of [`GB18030_PAIRS`].
    Gb18030,
    /// Python's `big5`, by [`BIG5`].
    Big5,
    /// Python's `big5hkscs`, by [`BIG5_HKSCS`] and [`HKSCS_PAIRS`].
    Big5Hkscs,
    /// Python's `euc_kr`, by [`EUC_KR`] and the make-up sequences of [`made_up`].
    EucKr,
}

impl Rule {
    /// The departures of a codec that [`paired`] reads two bytes at a time.
    fn departures(self) -> Option<&'static Departures> {
        match self {
            Self::Big5 => Some(&BIG5),
            Self::Big5Hkscs => Some(&BIG5_HKSCS),
            Self::EucKr => Some(&EUC_KR),
            Self::Plain | Self::EucJp | Self::Gbk | Self::Gb18030 => None,
        }
    }
}

impl Departures {
    /// The code point Python's own table reads `sequence` as.
    fn read(&self, sequence: u16) -> Option<u32> {
        let at = place(sequence)?;
        self.runs.iter().find_map(|run| {
            let first = place(run.first)?;
            let within = (run.first..=run.last).contains(&sequence);
            within.then(|| run.code.saturating_add(at.saturating_sub(first)))
        })
    }

    /// The sequence Python's own table writes `code` as.
    fn written(&self, code: u32) -> Option<u16> {
        self.runs.iter().filter(|run| run.written).find_map(|run| {
            let (first, last) = (place(run.first)?, place(run.last)?);
            let at = first.checked_add(code.checked_sub(run.code)?)?;
            let (lead, within) = (u8::try_from(at / 157).ok()?, u8::try_from(at % 157).ok()?);
            let trail = if within < 63 {
                within + 0x40
            } else {
                within - 63 + 0xA1
            };
            (at <= last).then(|| u16::from_be_bytes([lead, trail]))
        })
    }

    /// Whether Python's decoder rejects `sequence`, which the C library decodes.
    fn rejects(&self, sequence: u16) -> bool {
        let within = |&(first, last): &(u16, u16)| (first..=last).contains(&sequence);
        self.rejected.iter().any(within)
    }
}

/// The mapping between a codeset's bytes and code points.
enum Tables {
    Utf8,
    Latin1,
    /// `decoded[byte]` is the byte's code point in Python's codec, or [`escaped`] of a byte the
    /// codec leaves unassigned; `encoded` maps each assigned code point to its byte; `reader`
    /// converts the codeset's bytes to [`WIDE`] as the C library does.
    Charmap {
        decoded: Box<[u32; 256]>,
        encoded: HashMap<u32, u8>,
        reader: Mutex<Converter>,
    },
    /// The codeset's two `iconv` descriptors, and Python's departures from them.
    Multibyte(Mutex<Pair>, Rule),
}

/// The descriptors of a multi-byte codeset: `reader` converts its bytes to [`WIDE`], and `writer`
/// converts [`WIDE`] to its bytes.
struct Pair {
    reader: Converter,
    writer: Converter,
}

/// A panic in another holder leaves the descriptors usable because [`Converter::convert`]
/// resets its descriptor in every call.
fn held<T>(converters: &Mutex<T>) -> MutexGuard<'_, T> {
    converters.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `ruled` decodes `bytes` through `reader` as Python 3.9's codec of the codeset does under
/// `rule`. For [`Rule::EucJp`] it escapes each byte from 0x80 to 0x8D and from 0x90 to 0x9F,
/// decodes the runs between them, and reads U+FF5E as U+007E. For [`Rule::Gbk`] it escapes the
/// byte 0x80 where a character starts and converts each other character by itself, a byte below
/// 0x80 as its own code point and two bytes where `iconv` takes both. For [`Rule::Gb18030`] it
/// exchanges the code points of [`GB18030_PAIRS`]. For a rule with [`Departures`] it reads as
/// [`paired`] does.
fn ruled(reader: &Converter, rule: Rule, bytes: &[u8]) -> Vec<u32> {
    if let Some(departures) = rule.departures() {
        return paired(reader, rule, departures, bytes);
    }
    match rule {
        Rule::Plain | Rule::Big5 | Rule::Big5Hkscs | Rule::EucKr => streamed(reader, bytes),
        Rule::Gb18030 => streamed(reader, bytes).into_iter().map(exchanged).collect(),
        Rule::EucJp => {
            let rejected = |byte: &u8| matches!(byte, 0x80..=0x8D | 0x90..=0x9F);
            let mut codes = Vec::with_capacity(bytes.len());
            for run in bytes.split_inclusive(rejected) {
                let (body, last) = match run.split_last() {
                    Some((last, body)) if rejected(last) => (body, Some(*last)),
                    _ => (run, None),
                };
                codes.extend(streamed(reader, body));
                codes.extend(last.map(escaped));
            }
            for code in &mut codes {
                if *code == 0xFF5E {
                    *code = 0x7E;
                }
            }
            codes
        }
        Rule::Gbk => {
            let mut codes = Vec::with_capacity(bytes.len());
            let mut scratch = Vec::new();
            let mut rest = bytes;
            while let Some((&first, behind)) = rest.split_first() {
                if first <= 0x80 {
                    codes.push(escaped(first));
                    rest = behind;
                    continue;
                }
                let pair = &rest[..rest.len().min(2)];
                let (converted, output, ended) = reader.convert(pair, &mut scratch);
                let mut wide = wide(output);
                match (wide.next(), wide.next()) {
                    (Some(code), None) if ended != Ended::Stopped && converted == 2 => {
                        codes.push(code);
                        rest = &rest[2..];
                    }
                    _ => {
                        codes.push(escaped(first));
                        rest = behind;
                    }
                }
            }
            codes
        }
    }
}

/// `paired` decodes `bytes` as Python 3.9's `big5`, `big5hkscs` or `euc_kr` does with
/// `surrogateescape`. A byte below 0x80 is its own code point. A byte from 0x80 up leads two
/// bytes, which [`pair`] reads; if [`pair`] returns `None`, `paired` escapes the lead byte and
/// the next byte starts a character. Under [`Rule::EucKr`] the filler leads the eight bytes of
/// [`made_up`]. Where the input ends inside a character, Python's handler escapes the bytes from
/// 0x80 up at the front of the rest, four at most, and the decoder resumes behind them.
fn paired(reader: &Converter, rule: Rule, departures: &Departures, bytes: &[u8]) -> Vec<u32> {
    let mut codes = Vec::with_capacity(bytes.len());
    let mut scratch = Vec::new();
    let mut rest = bytes;
    while let Some((&first, behind)) = rest.split_first() {
        if first < 0x80 {
            codes.push(u32::from(first));
            rest = behind;
            continue;
        }
        let making = rule == Rule::EucKr && rest.starts_with(&FILLER.to_be_bytes());
        let needed = if making { 8 } else { 2 };
        if rest.len() < needed {
            let high = rest.iter().take(4).take_while(|byte| **byte >= 0x80);
            let escapes = high.count();
            codes.extend(rest[..escapes].iter().map(|&byte| escaped(byte)));
            rest = &rest[escapes..];
            continue;
        }
        let read = match rest.first_chunk::<8>().filter(|_| making) {
            Some(sequence) => made_up(sequence).map(|syllable| (syllable, None)),
            None => {
                let sequence = u16::from_be_bytes([first, rest[1]]);
                pair(reader, rule, departures, sequence, &mut scratch)
            }
        };
        match read {
            Some((code, second)) => {
                codes.push(code);
                codes.extend(second);
                rest = &rest[needed..];
            }
            None => {
                codes.push(escaped(first));
                rest = behind;
            }
        }
    }
    codes
}

/// `pair` reads the two bytes of `sequence` as Python's codec does: by [`HKSCS_PAIRS`] under
/// [`Rule::Big5Hkscs`], then by the runs of `departures`, and otherwise as the one code point
/// `iconv` converts both bytes to, unless `departures` rejects the sequence.
fn pair(
    reader: &Converter,
    rule: Rule,
    departures: &Departures,
    sequence: u16,
    scratch: &mut Vec<u8>,
) -> Option<(u32, Option<u32>)> {
    if rule == Rule::Big5Hkscs
        && let Some(&(_, letter, mark)) = HKSCS_PAIRS.iter().find(|pair| pair.0 == sequence)
    {
        return Some((letter, Some(mark)));
    }
    if let Some(code) = departures.read(sequence) {
        return Some((code, None));
    }
    if departures.rejects(sequence) {
        return None;
    }
    let (converted, output, ended) = reader.convert(&sequence.to_be_bytes(), scratch);
    let mut wide = wide(output);
    match (wide.next(), wide.next()) {
        (Some(code), None) if ended != Ended::Stopped && converted == 2 => Some((code, None)),
        _ => None,
    }
}

/// `departing` appends the bytes Python's `big5`, `big5hkscs` or `euc_kr` holds for the scalar
/// value `code`, from U+0080 up, and returns whether it holds any: the sequence of the runs of
/// `departures`; otherwise the two bytes `iconv` converts `code` to reversibly, unless `code`
/// is unwritten or `departures` maps or rejects the two-byte sequence; and under
/// [`Rule::EucKr`] the make-up sequence of a Hangul syllable with no such two bytes.
fn departing(
    rule: Rule,
    departures: &Departures,
    code: u32,
    writer: &Converter,
    bytes: &mut Vec<u8>,
) -> bool {
    if let Some(sequence) = departures.written(code) {
        bytes.extend_from_slice(&sequence.to_be_bytes());
        return true;
    }
    let mut scratch = Vec::new();
    let (converted, output, ended) = writer.convert(&code.to_le_bytes(), &mut scratch);
    let sequence = <[u8; 2]>::try_from(output)
        .ok()
        .filter(|_| ended == Ended::Whole && converted == 4)
        .map(u16::from_be_bytes)
        .filter(|&sequence| {
            !departures.unwritten.contains(&code)
                && !departures.rejects(sequence)
                && departures.read(sequence).is_none()
        });
    if let Some(sequence) = sequence {
        bytes.extend_from_slice(&sequence.to_be_bytes());
        return true;
    }
    let made = rule == Rule::EucKr && (0xAC00..=0xD7A3).contains(&code);
    if made {
        bytes.extend_from_slice(&making_up(code));
    }
    made
}

/// A locale's codec: the mapping, and the name `sys.stdout.encoding` holds under it.
pub struct Codec {
    stream: &'static str,
    tables: Tables,
}

/// The codec of a process whose tool root set none.
static UTF_8: Codec = Codec {
    stream: "utf-8",
    tables: Tables::Utf8,
};

static PROCESS: OnceLock<Codec> = OnceLock::new();

/// The first call sets the process's codec for the rest of the process's lifetime.
pub fn set(codec: Codec) {
    let _ = PROCESS.set(codec);
}

/// The process's codec: the one [`set`] stored, and UTF-8 before any call of [`set`].
pub fn process() -> &'static Codec {
    PROCESS.get().unwrap_or(&UTF_8)
}

pub fn decode(name: &OsStr) -> Text {
    process().decode(name.as_bytes())
}

pub fn argument(word: &OsStr) -> Text {
    process().argument(word.as_bytes())
}

/// `encode` gives the bytes of a path or an argument: [`Codec::encode`] of the process's codec
/// under [`Handler::Escape`].
///
/// # Errors
///
/// The `UnicodeEncodeError` of [`Codec::encode`].
pub fn encode(text: &Text) -> Result<OsString, Raised> {
    process()
        .encode(text, Handler::Escape)
        .map(OsString::from_vec)
}

/// `backslashed` gives `text` as the process's codec writes it to standard error.
pub fn backslashed(text: &Text) -> Vec<u8> {
    process()
        .encode(text, Handler::Backslash)
        .expect("backslashreplace gives bytes for every code point")
}

/// `hexed` writes `code` as Python's `backslashreplace` does.
fn hexed(code: u32) -> String {
    match code {
        0..0x100 => format!("\\x{code:02x}"),
        0x100..0x1_0000 => format!("\\u{code:04x}"),
        _ => format!("\\U{code:08x}"),
    }
}

impl Codec {
    pub fn utf8() -> Self {
        Self {
            stream: "utf-8",
            tables: Tables::Utf8,
        }
    }

    /// `named` builds the codec of `codeset`, a name as `nl_langinfo(CODESET)` gives it.
    ///
    /// # Errors
    ///
    /// [`Unknown`] for a codeset that is not `UTF-8`, `ISO-8859-1` or a row of [`CODESETS`], and
    /// for a row whose conversion `iconv_open` fails to open.
    pub fn named(codeset: &str) -> Result<Self, Unknown> {
        let unknown = || Unknown(codeset.to_owned());
        match codeset {
            "UTF-8" => return Ok(Self::utf8()),
            "ISO-8859-1" => {
                return Ok(Self {
                    stream: "iso8859-1",
                    tables: Tables::Latin1,
                });
            }
            _ => {}
        }
        let (_, stream, family) = CODESETS
            .iter()
            .find(|(name, _, _)| *name == codeset)
            .ok_or_else(unknown)?;
        let name = CString::new(codeset).map_err(|_| unknown())?;
        let reader = Converter::open(WIDE, &name).ok_or_else(unknown)?;
        let writer = Converter::open(&name, WIDE).ok_or_else(unknown)?;
        let tables = match family {
            Family::Multibyte => {
                let rule = match codeset {
                    "EUC-JP" => Rule::EucJp,
                    "GBK" => Rule::Gbk,
                    "GB18030" => Rule::Gb18030,
                    "BIG5" => Rule::Big5,
                    "BIG5-HKSCS" => Rule::Big5Hkscs,
                    "EUC-KR" => Rule::EucKr,
                    _ => Rule::Plain,
                };
                Tables::Multibyte(Mutex::new(Pair { reader, writer }), rule)
            }
            Family::Charmap => {
                let mut decoded = Box::new([0_u32; 256]);
                let mut encoded = HashMap::new();
                let mut scratch = Vec::new();
                for byte in 0..=u8::MAX {
                    let (converted, output, ended) = reader.convert(&[byte], &mut scratch);
                    let mut codes = wide(output);
                    // Python's codec of TIS-620 assigns the bytes 0x80 to 0x9F their own code
                    // points, and the C library rejects them.
                    let code = match (codes.next(), codes.next()) {
                        (Some(code), None) if ended != Ended::Stopped && converted == 1 => code,
                        _ if codeset == "TIS-620" && (0x80..=0x9F).contains(&byte) => {
                            u32::from(byte)
                        }
                        _ => escaped(byte),
                    };
                    if code != escaped(byte) || byte < 0x80 {
                        encoded.insert(code, byte);
                    }
                    decoded[usize::from(byte)] = code;
                }
                Tables::Charmap {
                    decoded,
                    encoded,
                    reader: Mutex::new(reader),
                }
            }
        };
        Ok(Self { stream, tables })
    }

    /// The name `sys.stdout.encoding` holds under this codec.
    pub fn stream(&self) -> &'static str {
        self.stream
    }

    /// `argument` reads one word of the argument vector as the C library's `mbstowcs` decodes it
    /// for the interpreter, with `surrogateescape`: for a [`CODESETS`] entry, `argument` maps
    /// all-ASCII input directly to code points and passes other input through [`streamed`] on
    /// the C library's own tables, which compose a CP1255 letter with the point behind it. It
    /// reads UTF-8 and ISO-8859-1 as [`Codec::decode`] does.
    ///
    /// # Panics
    ///
    /// As [`Codec::decode`].
    pub fn argument(&self, bytes: &[u8]) -> Text {
        let codes = match &self.tables {
            Tables::Utf8 | Tables::Latin1 => return self.decode(bytes),
            _ if bytes.is_ascii() => bytes.iter().map(|&byte| u32::from(byte)).collect(),
            Tables::Charmap { reader, .. } => streamed(&held(reader), bytes),
            Tables::Multibyte(pair, _) => streamed(&held(pair).reader, bytes),
        };
        Text::from_code_points(codes).expect("a codeset decodes to code points up to U+10FFFF")
    }

    /// `decode` reads a name or an environment value as Python 3.9's codec does, with
    /// `surrogateescape`. When `bytes.is_ascii()` holds, a multi-byte codec reads the bytes as
    /// their own code points; it reads every other input through [`ruled`] under its [`Rule`].
    ///
    /// # Panics
    ///
    /// `decode` panics where `iconv` gives a value above U+10FFFF, which no codeset of
    /// [`CODESETS`] holds.
    pub fn decode(&self, bytes: &[u8]) -> Text {
        let codes: Vec<u32> = match &self.tables {
            Tables::Utf8 => return Text::from_os(OsStr::from_bytes(bytes)),
            Tables::Latin1 => bytes.iter().map(|&byte| u32::from(byte)).collect(),
            Tables::Charmap { decoded, .. } => bytes
                .iter()
                .map(|&byte| decoded[usize::from(byte)])
                .collect(),
            Tables::Multibyte(..) if bytes.is_ascii() => {
                bytes.iter().map(|&byte| u32::from(byte)).collect()
            }
            Tables::Multibyte(pair, rule) => ruled(&held(pair).reader, *rule, bytes),
        };
        Text::from_code_points(codes).expect("a codeset decodes to code points up to U+10FFFF")
    }

    /// `encode` writes each code point of `text` as [`Codec::put`] gives it; under BIG5-HKSCS it
    /// writes a letter and the combining mark behind it as the one sequence of [`HKSCS_PAIRS`].
    /// Code points with no
    /// bytes go to `handler` as Python groups them: a multi-byte codec hands over one code point,
    /// and every other codec the whole run of them. [`Handler::Backslash`] writes each as its
    /// escape. [`Handler::Escape`] writes a run that holds only U+DC80 to U+DCFF as their low
    /// bytes.
    ///
    /// # Errors
    ///
    /// The `UnicodeEncodeError` of [`Codec::refused`]: under [`Handler::Strict`] for the whole
    /// run; under [`Handler::Escape`] for the whole run of a one-byte table or a multi-byte
    /// codec, and for UTF-8 and ISO-8859-1 from the run's first code point outside U+DC80 to
    /// U+DCFF to its end.
    pub fn encode(&self, text: &Text, handler: Handler) -> Result<Vec<u8>, Raised> {
        let codes: Vec<u32> = text.code_points().collect();
        let pair = match &self.tables {
            Tables::Multibyte(pair, _) => Some(held(pair)),
            _ => None,
        };
        let writer = pair.as_ref().map(|pair| &pair.writer);
        let prefixed = matches!(self.tables, Tables::Utf8 | Tables::Latin1);
        let low = |code: &u32| (0xDC80..=0xDCFF).contains(code);
        let mut bytes = Vec::with_capacity(codes.len());
        let mut at = 0_usize;
        while let Some(&code) = codes.get(at) {
            if let Some(sequence) = self.joined(code, codes.get(at.saturating_add(1)).copied()) {
                bytes.extend_from_slice(&sequence.to_be_bytes());
                at = at.saturating_add(2);
                continue;
            }
            if self.put(code, writer, &mut bytes) {
                at = at.saturating_add(1);
                continue;
            }
            let mut end = at.saturating_add(1);
            while writer.is_none()
                && codes
                    .get(end)
                    .is_some_and(|&next| !self.put(next, writer, &mut Vec::new()))
            {
                end = end.saturating_add(1);
            }
            let run = &codes[at..end];
            let escapable = run.iter().take_while(|code| low(code)).count();
            let start = match handler {
                Handler::Backslash => {
                    for &code in run {
                        bytes.extend_from_slice(hexed(code).as_bytes());
                    }
                    None
                }
                Handler::Escape if escapable == run.len() => {
                    bytes.extend(
                        run.iter()
                            .map(|code| u8::try_from(code & 0xFF).unwrap_or(u8::MAX)),
                    );
                    None
                }
                Handler::Escape if prefixed => Some(at.saturating_add(escapable)),
                Handler::Escape | Handler::Strict => Some(at),
            };
            if let Some(start) = start {
                return Err(self.refused(&codes, start, end));
            }
            at = end;
        }
        Ok(bytes)
    }

    fn joined(&self, code: u32, next: Option<u32>) -> Option<u16> {
        let Tables::Multibyte(_, Rule::Big5Hkscs) = self.tables else {
            return None;
        };
        let held = |&&(_, letter, mark): &&(u16, u32, u32)| letter == code && Some(mark) == next;
        HKSCS_PAIRS.iter().find(held).map(|pair| pair.0)
    }

    /// `put` appends the bytes the codec holds for `code` to `bytes` and returns `true`, or
    /// returns `false` and leaves `bytes` as it is. A multi-byte codec takes `writer`, its
    /// descriptor from [`WIDE`], and writes a code point below U+0080 as its own byte. It holds
    /// no bytes for a surrogate, for U+0080 to U+009F or U+FF5E under [`Rule::EucJp`], for U+20AC
    /// under [`Rule::Gbk`], or for a code point that `iconv` rejects, converts to zero bytes or
    /// counts as converted irreversibly. A rule with [`Departures`] writes as [`departing`] does.
    fn put(&self, code: u32, writer: Option<&Converter>, bytes: &mut Vec<u8>) -> bool {
        match (&self.tables, writer) {
            (Tables::Utf8, _) => char::from_u32(code).is_some_and(|scalar| {
                bytes.extend_from_slice(scalar.encode_utf8(&mut [0; 4]).as_bytes());
                true
            }),
            (Tables::Latin1, _) => u8::try_from(code).is_ok_and(|byte| {
                bytes.push(byte);
                true
            }),
            (Tables::Charmap { encoded, .. }, _) => encoded.get(&code).is_some_and(|&byte| {
                bytes.push(byte);
                true
            }),
            (Tables::Multibyte(_, rule), Some(writer)) => {
                if let Some(byte) = u8::try_from(code).ok().filter(u8::is_ascii) {
                    bytes.push(byte);
                    return true;
                }
                let refused = match rule {
                    Rule::EucJp => (0x80..=0x9F).contains(&code) || code == 0xFF5E,
                    Rule::Gbk => code == 0x20AC,
                    _ => false,
                };
                if refused || char::from_u32(code).is_none() {
                    return false;
                }
                if let Some(departures) = rule.departures() {
                    return departing(*rule, departures, code, writer, bytes);
                }
                let code = match rule {
                    Rule::Gb18030 => exchanged(code),
                    _ => code,
                };
                let mut scratch = Vec::new();
                let (converted, output, ended) = writer.convert(&code.to_le_bytes(), &mut scratch);
                let held = ended == Ended::Whole && converted == 4 && !output.is_empty();
                if held {
                    bytes.extend_from_slice(output);
                }
                held
            }
            (Tables::Multibyte(..), None) => false,
        }
    }

    /// `refused` is the `UnicodeEncodeError` Python raises for the code points `start..end` of
    /// `codes`, a nonempty range.
    fn refused(&self, codes: &[u32], start: usize, end: usize) -> Raised {
        let (name, reason) = match &self.tables {
            Tables::Utf8 => ("utf-8", "surrogates not allowed"),
            Tables::Latin1 => ("latin-1", "ordinal not in range(256)"),
            Tables::Charmap { .. } => ("charmap", "character maps to <undefined>"),
            Tables::Multibyte(..) => (self.stream, "illegal multibyte sequence"),
        };
        let last = end.saturating_sub(1);
        let place = if start == last {
            let shown = codes
                .get(start)
                .map_or_else(String::new, |&code| hexed(code));
            format!("character '{shown}' in position {start}")
        } else {
            format!("characters in position {start}-{last}")
        };
        Raised::new(
            "UnicodeEncodeError",
            format!("'{name}' codec can't encode {place}: {reason}"),
        )
    }
}

/// `codeset` gives `nl_langinfo(CODESET)` of the locale `name`, and `None` where `newlocale`
/// builds no locale for `name`. The query leaves the process's own locale as it is.
#[cfg(target_os = "linux")]
fn codeset(name: &OsStr) -> Option<String> {
    let name = CString::new(name.as_bytes()).ok()?;
    // SAFETY: `newlocale` reads the NUL-terminated `name`, which lives through the call, and
    // takes a null base. `nl_langinfo_l` returns a NUL-terminated string the locale object owns,
    // and `codeset` copies the string before calling `freelocale` once.
    unsafe {
        let locale = libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return None;
        }
        let found = libc::nl_langinfo_l(libc::CODESET, locale);
        let codeset =
            (!found.is_null()).then(|| CStr::from_ptr(found).to_string_lossy().into_owned());
        libc::freelocale(locale);
        codeset
    }
}

#[cfg(not(target_os = "linux"))]
fn codeset(_name: &OsStr) -> Option<String> {
    None
}

/// `of_environment` gives the codec of the locale that `LC_ALL`, `LC_CTYPE` or `LANG` names in
/// this process's environment, the first of them that is set and nonempty, and `None`, which
/// leaves UTF-8, where none is, where the name is `C` or `POSIX` and where [`codeset`] gives
/// `None`. A tool root calls it once and passes the codec to [`set`].
///
/// # Errors
///
/// `of_environment` returns the [`Unknown`] of [`Codec::named`].
pub fn of_environment() -> Result<Option<Codec>, Unknown> {
    let name = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(std::env::var_os)
        .find(|value| !value.is_empty());
    match name.filter(|name| name != "C" && name != "POSIX") {
        Some(name) => codeset(&name)
            .map(|codeset| Codec::named(&codeset))
            .transpose(),
        None => Ok(None),
    }
}

#[cfg(test)]
#[path = "locale_tests.rs"]
mod tests;
