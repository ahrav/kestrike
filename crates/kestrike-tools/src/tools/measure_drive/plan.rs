//! The plan, the driver's second input beside the tape: seven lines, each a name, a space and its
//! values, in the order `run`, `object_bytes`, `metadata_bytes`, `concurrency`, `steady_s`,
//! `saturation_s` and `workload_sha256`. The last line names the workload file the plan was made
//! from: the SHA-256 of that file's bytes, which the plan's maker computes and hands over as
//! text, and which the tape's reader holds a tape's header to. [`Plan::read`] takes a text only
//! where [`Plan::text`] writes it again byte for byte, so a plan has one text.

pub const RUN_MAX_BYTES: usize = 64;
pub const CLASSES_MAX: usize = 64;
/// A class's metadata and body stand in one buffer, so a size is bounded.
pub const SIZE_MAX_BYTES: u64 = 1 << 32;
pub const CONCURRENCY_MAX: u64 = 1024;
pub const DURATION_MAX_S: u64 = 86_400;
/// The digits of a SHA-256 as a plan and a tape's header write it.
pub const DIGEST_DIGITS: usize = 64;

/// Every `Plan` holds values inside the bounds above, one metadata size for each body size, a
/// workload digest of [`DIGEST_DIGITS`] lowercase hexadecimal digits, and
/// no class whose buffer the target cannot hold: the sum of a class's two sizes, rounded up to a
/// word of eight bytes, is at most the target's `isize::MAX`, the most bytes one allocation takes,
/// so neither the sum nor its rounding overflows a `usize`. The fields are private, so a `Plan`
/// comes from [`Plan::new`] and [`Plan::read`] alone and no sibling
/// file holds one outside those bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    run: String,
    /// The body size of each class, in the order of the tape's class numbers.
    object_bytes: Vec<usize>,
    metadata_bytes: Vec<usize>,
    concurrency: usize,
    steady_s: u64,
    saturation_s: u64,
    workload_sha256: String,
}

fn bounded<T: TryFrom<u64>>(name: &str, value: u64, low: u64, high: u64) -> Result<T, String> {
    let held = (low..=high).contains(&value).then_some(value);
    let fits = held.and_then(|value| T::try_from(value).ok());
    fits.ok_or_else(|| format!("{name} holds a value outside {low} to {high}"))
}

/// Whether one allocation of a target whose pointer has `pointer_bits` bits, 1 to 64, holds the
/// buffer of a class: its metadata and its body, rounded up to a word of eight bytes. An
/// allocation takes at most the target's `isize::MAX` bytes.
fn buffered(metadata: u64, body: u64, pointer_bits: u32) -> bool {
    let most = (1_u64 << (pointer_bits - 1)) - 1;
    let sum = metadata.checked_add(body);
    let buffer = sum.and_then(|sum| sum.checked_next_multiple_of(8));
    buffer.is_some_and(|bytes| bytes <= most)
}

/// Whether `text` is a SHA-256 in the one form a plan and a tape's header write it.
pub(super) fn digest_formed(text: &str) -> bool {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    text.len() == DIGEST_DIGITS && text.bytes().all(hex)
}

impl Plan {
    /// The plan of these values on this build's target. `workload_sha256` is the SHA-256 of the
    /// bytes of the workload file the values were read from, as the plan's maker computed it.
    ///
    /// # Errors
    ///
    /// A sentence that names the first value outside its bound or its form, in the order of the
    /// plan's lines, with the refusal of [`Plan::classes`] for the target's own pointer.
    pub fn new(
        run: &str,
        object_bytes: &[u64],
        metadata_bytes: &[u64],
        concurrency: u64,
        steady_s: u64,
        saturation_s: u64,
        workload_sha256: &str,
    ) -> Result<Plan, String> {
        let named = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        if run.is_empty() || run.len() > RUN_MAX_BYTES || !run.bytes().all(named) {
            let form = "bytes of lower-case letters, digits and hyphens";
            return Err(format!("run is not 1 to {RUN_MAX_BYTES} {form}"));
        }
        let (object_bytes, metadata_bytes) =
            Plan::classes(usize::BITS, object_bytes, metadata_bytes)?;
        let concurrency = bounded("concurrency", concurrency, 1, CONCURRENCY_MAX)?;
        let steady_s = bounded("steady_s", steady_s, 1, DURATION_MAX_S)?;
        let saturation_s = bounded("saturation_s", saturation_s, 1, DURATION_MAX_S)?;
        if !digest_formed(workload_sha256) {
            let form = "lowercase hexadecimal digits";
            return Err(format!("workload_sha256 is not {DIGEST_DIGITS} {form}"));
        }
        Ok(Plan {
            run: run.to_owned(),
            object_bytes,
            metadata_bytes,
            concurrency,
            steady_s,
            saturation_s,
            workload_sha256: workload_sha256.to_owned(),
        })
    }

    /// The body sizes and the metadata sizes of a plan's classes as a target whose pointer has
    /// `pointer_bits` bits takes them. A
    /// count above this build's own reads as this build's, and 0 as 1, so a plan holds no class
    /// that this build's target cannot buffer, whatever count is given.
    ///
    /// # Errors
    ///
    /// That the two lists do not hold one size each for 1 to [`CLASSES_MAX`] classes, 64; a
    /// sentence that names the first size outside its bound, a body outside 1 to
    /// [`SIZE_MAX_BYTES`], 4,294,967,296 bytes, and behind every body a metadata outside 0 to
    /// that many; or that a class is more bytes than one allocation of the target takes, which
    /// a target of a narrower pointer gives for sizes inside those bounds; in that order.
    pub fn classes(
        pointer_bits: u32,
        object_bytes: &[u64],
        metadata_bytes: &[u64],
    ) -> Result<(Vec<usize>, Vec<usize>), String> {
        let classes = object_bytes.len();
        if classes == 0 || classes > CLASSES_MAX || metadata_bytes.len() != classes {
            let sizes = "object_bytes and metadata_bytes";
            return Err(format!(
                "{sizes} do not hold one size each for 1 to {CLASSES_MAX} classes"
            ));
        }
        let sizes = |name: &str, values: &[u64], low: u64| {
            let bound = |&value| bounded(name, value, low, SIZE_MAX_BYTES);
            values.iter().map(bound).collect::<Result<Vec<usize>, _>>()
        };
        let (object, metadata) = (
            sizes("object_bytes", object_bytes, 1)?,
            sizes("metadata_bytes", metadata_bytes, 0)?,
        );
        let pointer_bits = pointer_bits.clamp(1, usize::BITS);
        let held = |(&metadata, &body): (&u64, &u64)| buffered(metadata, body, pointer_bits);
        if !metadata_bytes.iter().zip(object_bytes).all(held) {
            let more = "more bytes than one allocation of the target takes";
            return Err(format!("a class's metadata and body are {more}"));
        }
        Ok((object, metadata))
    }

    pub(super) fn run(&self) -> &str {
        &self.run
    }

    /// The SHA-256 of the workload file the plan was made from.
    pub(super) fn workload_sha256(&self) -> &str {
        &self.workload_sha256
    }

    /// The metadata size and the body size of `class`, and `None` for a class the plan holds no
    /// size for.
    pub(super) fn sizes(&self, class: u64) -> Option<(usize, usize)> {
        let class = usize::try_from(class).ok()?;
        Some((
            *self.metadata_bytes.get(class)?,
            *self.object_bytes.get(class)?,
        ))
    }

    pub(super) fn concurrency(&self) -> usize {
        self.concurrency
    }

    pub(super) fn steady_s(&self) -> u64 {
        self.steady_s
    }

    pub(super) fn saturation_s(&self) -> u64 {
        self.saturation_s
    }

    /// The plan's one text: seven lines, each a name, a space and its values and each ended by
    /// a line feed, in the order `run`, `object_bytes`, `metadata_bytes`, `concurrency`,
    /// `steady_s`, `saturation_s` and `workload_sha256`. The sizes of a line stand in the
    /// classes' order with one space between two, and the last line's value is the workload
    /// file's SHA-256 in 64 lowercase hexadecimal digits.
    pub fn text(&self) -> String {
        let joined = |sizes: &[usize]| {
            let words: Vec<String> = sizes.iter().map(usize::to_string).collect();
            words.join(" ")
        };
        format!(
            "run {}\nobject_bytes {}\nmetadata_bytes {}\nconcurrency {}\nsteady_s {}\nsaturation_s {}\nworkload_sha256 {}\n",
            self.run,
            joined(&self.object_bytes),
            joined(&self.metadata_bytes),
            self.concurrency,
            self.steady_s,
            self.saturation_s,
            self.workload_sha256
        )
    }

    /// The plan of the text [`Plan::text`] writes for it.
    ///
    /// # Errors
    ///
    /// First, in the lines' order, the first of the seven lines that is absent or out of its
    /// place, or that holds a value that is no number where its line holds numbers; then the
    /// refusal of [`Plan::new`] for the values read; then that the text is not the seven lines
    /// as the tool writes them, for a text that holds the values in another form, as a number
    /// with a zero ahead of it, a word behind a line's values or a line behind the seventh.
    pub fn read(text: &str) -> Result<Plan, String> {
        let mut lines = text.lines();
        let mut values = |name: &str| {
            let line = lines.next().and_then(|line| line.strip_prefix(name));
            let values = line.and_then(|values| values.strip_prefix(' '));
            values.ok_or_else(|| format!("the line {name} is absent or out of its place"))
        };
        let run = values("run")?;
        // A line's values split into one word or more, so a line of one number holds it first,
        // and the comparison below refuses a line that holds a word behind it.
        let mut numbers = |name: &str| {
            let words = values(name)?.split(' ');
            let read: Option<Vec<u64>> = words.map(|word| word.parse().ok()).collect();
            read.ok_or_else(|| format!("{name} holds a value that is no number"))
        };
        let plan = Plan::new(
            run,
            &numbers("object_bytes")?,
            &numbers("metadata_bytes")?,
            numbers("concurrency")?[0],
            numbers("steady_s")?[0],
            numbers("saturation_s")?[0],
            values("workload_sha256")?,
        )?;
        match plan.text() == text {
            true => Ok(plan),
            false => {
                Err("the text is not the seven lines of a plan as the tool writes them".into())
            }
        }
    }
}
