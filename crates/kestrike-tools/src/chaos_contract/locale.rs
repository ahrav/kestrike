//! The validator decodes names and encodes paths and output with the codec of the process's
//! locale. The tool root sets that codec once, before the first check. While it is unset the codec
//! is UTF-8, and the tool root leaves it unset under the C and POSIX locales, a locale the host
//! does not install and a UTF-8 locale.
//!
//! [`decode`] reads a file name, a link's target, an environment value or an argument: each
//! sequence the codeset holds becomes its code points and each other byte from 0x80 up the
//! surrogate U+DC00 plus the byte, Python's `surrogateescape`. A [`Text`] orders and compares by
//! code point, so two names order by the code points the codec decodes them to. [`encode`] writes
//! a text back under one of Python's three handlers and gives Python 3.9's `UnicodeEncodeError`
//! where the codec holds no bytes for a code point.
//!
//! The validator implements UTF-8 and ISO-8859-1 directly. For a codeset of [`CODESETS`] it uses
//! the C library's `iconv`: a one-byte codeset as a table of its 256 bytes, read once when the
//! codec is built, and a multi-byte codeset by direct conversion. When `iconv` rejects a byte, the
//! decoder escapes it and resumes at the next byte.
//!
//! For each row of [`CODESETS`], the C library's tables equal those of Python 3.9's codec of the
//! same name over every byte of a one-byte codeset, and over every one-byte and two-byte sequence
//! and the encoding of every scalar value of a multi-byte codeset, with these exceptions, where
//! the validator reads and writes the C library's mapping:
//!
//! - `TIS-620`: Python decodes the bytes 0x80 to 0x9F as U+0080 to U+009F, and the C library
//!   rejects them.
//! - `BIG5`, `BIG5-HKSCS`, `EUC-JP` and `EUC-KR`: the C library decodes bytes from 0x80 to 0x9F
//!   that Python rejects, and the two differ in a part of their two-byte and three-byte tables.
//! - `GBK`: the C library decodes the byte 0x80 as U+20AC, and Python rejects it.
//! - `GB18030`: the two differ in nineteen two-byte sequences and thirty-eight code points.
//!
//! [`Codec::named`] returns [`Unknown`] for every other codeset, `ARMSCII-8`, `EUC-TW` and
//! `GEORGIAN-PS` included, for which Python 3.9 has no codec.
//!
//! The validator's path resolver and its joins work on the encoded bytes. A codeset of
//! [`CODESETS`] keeps each byte below 0x40 as one code point of its own, so a path splits at the
//! same slashes as bytes and as text.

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

/// `Unknown` holds the codeset name that [`Codec::named`] did not find in [`CODESETS`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unknown(pub String);

/// `Converter` closes its `iconv` descriptor on drop.
struct Converter(libc::iconv_t);

impl Converter {
    /// `open` gives a descriptor that converts `from` to `to`, and `None` where `iconv_open`
    /// fails.
    fn open(to: &CStr, from: &CStr) -> Option<Self> {
        // SAFETY: both names are NUL-terminated and live through the call.
        let descriptor = unsafe { libc::iconv_open(to.as_ptr(), from.as_ptr()) };
        // `iconv_open` reports a failure as the all-ones pointer.
        (descriptor as usize != usize::MAX).then(|| Self(descriptor))
    }

    /// `convert` converts a prefix of `input` into a buffer and flushes pending bytes into that
    /// buffer. It resets the descriptor, then appends the buffered bytes to `output`. It returns
    /// the number of bytes consumed and a flag that is `false` if `iconv` fails while processing
    /// `input`.
    fn convert(&self, input: &[u8], output: &mut Vec<u8>) -> (usize, bool) {
        let mut buffer = vec![0_u8; input.len().saturating_mul(4).saturating_add(16)];
        let mut source = input.as_ptr().cast_mut().cast::<libc::c_char>();
        let mut left = input.len();
        let mut target = buffer.as_mut_ptr().cast::<libc::c_char>();
        let mut free = buffer.len();
        // SAFETY: `source` and `left` name the initialized bytes of `input`, which `iconv` reads
        // and does not write; `target` and `free` name the bytes of `buffer`. Both outlive the
        // calls, and `iconv` advances each pointer by at most its count. `self.0` is the open
        // descriptor `open` stored.
        let whole = unsafe {
            let result = libc::iconv(
                self.0,
                &raw mut source,
                &raw mut left,
                &raw mut target,
                &raw mut free,
            );
            let (none, zero) = (std::ptr::null_mut(), std::ptr::null_mut());
            libc::iconv(self.0, none, zero, &raw mut target, &raw mut free);
            libc::iconv(self.0, none, zero, none, zero);
            result != usize::MAX
        };
        let written = buffer.len().saturating_sub(free);
        output.extend_from_slice(&buffer[..written]);
        (input.len().saturating_sub(left), whole)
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
/// [`escaped`] of that byte and converts the rest from the initial state.
fn streamed(converter: &Converter, bytes: &[u8]) -> Vec<u32> {
    let mut codes = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        let mut output = Vec::new();
        let (converted, whole) = converter.convert(rest, &mut output);
        codes.extend(wide(&output));
        rest = &rest[converted.min(rest.len())..];
        if let Some((&first, behind)) = rest.split_first().filter(|_| !whole || converted == 0) {
            codes.push(escaped(first));
            rest = behind;
        }
    }
    codes
}

/// The mapping between a codeset's bytes and code points.
enum Tables {
    Utf8,
    Latin1,
    /// `decoded[byte]` is the byte's code point, or [`escaped`] of a byte the codeset leaves
    /// unassigned; `encoded` maps each assigned code point to its byte.
    Charmap {
        decoded: Box<[u32; 256]>,
        encoded: HashMap<u32, u8>,
    },
    /// The codeset's two `iconv` descriptors.
    Multibyte(Mutex<Pair>),
}

/// The descriptors of a multi-byte codeset: `reader` converts its bytes to [`WIDE`], and `writer`
/// converts [`WIDE`] to its bytes.
struct Pair {
    reader: Converter,
    writer: Converter,
}

// SAFETY: an `iconv` descriptor is bound to no thread. A `Pair` is reached through its `Mutex`
// alone, so one thread at a time calls `iconv` on its descriptors.
unsafe impl Send for Pair {}

/// `held` locks `pair`. A panic of another holder leaves the descriptors usable, since
/// [`Converter::convert`] resets its descriptor in every call.
fn held(pair: &Mutex<Pair>) -> MutexGuard<'_, Pair> {
    pair.lock().unwrap_or_else(PoisonError::into_inner)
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
            Family::Multibyte => Tables::Multibyte(Mutex::new(Pair { reader, writer })),
            Family::Charmap => {
                let mut decoded = Box::new([0_u32; 256]);
                let mut encoded = HashMap::new();
                for byte in 0..=u8::MAX {
                    let mut output = Vec::new();
                    let (converted, whole) = reader.convert(&[byte], &mut output);
                    let mut codes = wide(&output);
                    let code = match (codes.next(), codes.next()) {
                        (Some(code), None) if whole && converted == 1 => {
                            encoded.insert(code, byte);
                            code
                        }
                        _ => escaped(byte),
                    };
                    decoded[usize::from(byte)] = code;
                }
                Tables::Charmap { decoded, encoded }
            }
        };
        Ok(Self { stream, tables })
    }

    /// The name `sys.stdout.encoding` holds under this codec.
    pub fn stream(&self) -> &'static str {
        self.stream
    }

    /// `decode` uses `surrogateescape`. When `bytes.is_ascii()` holds, a multi-byte codec reads
    /// the bytes as their own code points; it reads every other input through [`streamed`].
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
            Tables::Multibyte(_) if bytes.is_ascii() => {
                bytes.iter().map(|&byte| u32::from(byte)).collect()
            }
            Tables::Multibyte(pair) => streamed(&held(pair).reader, bytes),
        };
        Text::from_code_points(codes).expect("a codeset decodes to code points up to U+10FFFF")
    }

    /// `encode` writes each code point of `text` as [`Codec::put`] gives it. Code points with no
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
            Tables::Multibyte(pair) => Some(held(pair)),
            _ => None,
        };
        let writer = pair.as_ref().map(|pair| &pair.writer);
        let prefixed = matches!(self.tables, Tables::Utf8 | Tables::Latin1);
        let low = |code: &u32| (0xDC80..=0xDCFF).contains(code);
        let mut bytes = Vec::with_capacity(codes.len());
        let mut at = 0_usize;
        while let Some(&code) = codes.get(at) {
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

    /// `put` appends the bytes the codec holds for `code` to `bytes` and returns `true`, or
    /// returns `false` and leaves `bytes` as it is. A multi-byte codec takes `writer`, its
    /// descriptor from [`WIDE`], writes a code point below U+0080 as its own byte, and holds no
    /// bytes for a surrogate or for a code point that `iconv` rejects or converts to no byte.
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
            (Tables::Multibyte(_), Some(writer)) => {
                if let Some(byte) = u8::try_from(code).ok().filter(u8::is_ascii) {
                    bytes.push(byte);
                    return true;
                }
                if char::from_u32(code).is_none() {
                    return false;
                }
                let mut output = Vec::new();
                let (converted, whole) = writer.convert(&code.to_le_bytes(), &mut output);
                let held = whole && converted == 4 && !output.is_empty();
                if held {
                    bytes.extend_from_slice(&output);
                }
                held
            }
            (Tables::Multibyte(_), None) => false,
        }
    }

    /// `refused` is the `UnicodeEncodeError` Python raises for the code points `start..end` of
    /// `codes`, a nonempty range.
    fn refused(&self, codes: &[u32], start: usize, end: usize) -> Raised {
        let (name, reason) = match &self.tables {
            Tables::Utf8 => ("utf-8", "surrogates not allowed"),
            Tables::Latin1 => ("latin-1", "ordinal not in range(256)"),
            Tables::Charmap { .. } => ("charmap", "character maps to <undefined>"),
            Tables::Multibyte(_) => (self.stream, "illegal multibyte sequence"),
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

#[cfg(test)]
#[path = "locale_tests.rs"]
mod tests;
