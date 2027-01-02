//! The stamp every 4,096-byte block of a stamped write holds, so that a block read back names the one write that
//! left it: no two writes of one block carry the same bytes.

/// The bytes of one stamped block.
pub(super) const BLOCK: usize = 4096;
/// The bytes of one stamped write, one unit of a trial's region: the span of the parent's dispatch helper.
pub(super) const UNIT: u32 = super::super::SPAN;
/// The bytes of one copy of a stamp; a block holds its stamp in every cell.
const CELL: usize = 32;
/// The last three bytes of every cell.
const MARK: [u8; 3] = *b"kfp";
/// The bytes of a stamped block in words, as a record's header states them.
pub(super) const LAYOUT: &str = "every 32-byte cell of a 4096-byte block, little-endian: the nonce (8 bytes), the \
                                 write's sequence number (8), which counts from zero in each trial, the block's \
                                 number (8), the trial (4), the form (1; 0 other-keys, 1 restart), the bytes \
                                 'kfp'; the nonce, the trial and the sequence number together name one write";
/// The bytes of a stamped block in words, as the header of a record of the own key's form states them: the
/// words of [`LAYOUT`] with that form's value beside the two it names. A record of another form states
/// [`LAYOUT`] as it stands.
pub(super) const OWN_KEY_LAYOUT: &str = "every 32-byte cell of a 4096-byte block, little-endian: the nonce (8 bytes), \
                                         the write's sequence number (8), which counts from zero in each trial, \
                                         the block's number (8), the trial (4), the form (1; 0 other-keys, 1 \
                                         restart, 2 own-key), the bytes 'kfp'; the nonce, the trial and the \
                                         sequence number together name one write";
/// The bytes of a stamped block in words, as the header of a record states them whose run holds a control: the
/// words of [`LAYOUT`] with the value of the form's byte that the issuer's plant carries and no writer stamps.
pub(super) const PLANT_LAYOUT: &str = "every 32-byte cell of a 4096-byte block, little-endian: the nonce (8 bytes), \
                                       the write's sequence number (8), which counts from zero in each trial, \
                                       the block's number (8), the trial (4), the form (1; 0 other-keys, 1 \
                                       restart, 3 the issuer's plant in a control, which no write of a holder \
                                       carries), the bytes 'kfp'; the nonce, the trial and the sequence number \
                                       together name one write; a control is numbered 2147483648 and up in \
                                       the trial's place, and its plant carries the issuer's nonce and the \
                                       sequence number 0";

/// The forms of the case, each run and recorded apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// A holder's writes in flight on one host at the fence of the issuer's key on the other.
    OtherKeys,
    /// An earlier incarnation's writes outstanding at a controller disable, then its successor's self preempt.
    Restart,
    /// One incarnation's writes in flight at its own Preempt-and-Abort of its own key, sent over the attach that
    /// carries them with no controller disable ahead.
    OwnKey,
    /// No form of a case: the mark of the one write an issuer plants in a control of the other keys' form.
    /// No writer is of this form, so no write of a holder carries it.
    Plant,
}

impl Form {
    /// The form's word in the record and the output lines.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::OtherKeys => "other-keys",
            Self::Restart => "restart",
            Self::OwnKey => "own-key",
            Self::Plant => "plant",
        }
    }
}

/// What one block of a stamped write names: the form and the nonce of the writer's run, the trial, the write's
/// sequence number, which counts from zero in each trial, and the block's number on the device, in blocks of
/// [`BLOCK`] bytes. The nonce, the trial and the sequence number together name one write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) form: Form,
    pub(super) nonce: u64,
    pub(super) trial: u32,
    pub(super) sequence: u64,
    pub(super) block: u64,
}

impl Stamp {
    /// The stamp as a record holds it.
    pub(super) fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "form": self.form.name(),
            "nonce": format!("{:#018x}", self.nonce),
            "trial": self.trial,
            "sequence": self.sequence,
            "block": self.block,
        })
    }

    fn cell(&self) -> [u8; CELL] {
        let mut cell = [0; CELL];
        cell[..8].copy_from_slice(&self.nonce.to_le_bytes());
        cell[8..16].copy_from_slice(&self.sequence.to_le_bytes());
        cell[16..24].copy_from_slice(&self.block.to_le_bytes());
        cell[24..28].copy_from_slice(&self.trial.to_le_bytes());
        cell[28] = self.form as u8;
        cell[29..].copy_from_slice(&MARK);
        cell
    }

    /// Fills `bytes`, whole blocks that start at device block `self.block`, each block with its own stamp in every
    /// cell.
    pub(super) fn fill(mut self, bytes: &mut [u8]) {
        for block in bytes.chunks_mut(BLOCK) {
            let cell = self.cell();
            block
                .chunks_mut(CELL)
                .for_each(|at| at.copy_from_slice(&cell));
            self.block += 1;
        }
    }

    /// The stamp of the cell that holds byte `at` of `bytes`, which start on a block's first byte; `None` where
    /// that cell holds no stamp.
    pub(super) fn at(bytes: &[u8], at: usize) -> Option<Self> {
        let cell = bytes.get(at - at % CELL..)?.first_chunk::<CELL>()?;
        let word =
            |from: usize| u64::from_le_bytes(*cell[from..].first_chunk().expect("eight bytes"));
        let form = match cell[28] {
            0 => Form::OtherKeys,
            1 => Form::Restart,
            2 => Form::OwnKey,
            3 => Form::Plant,
            _ => return None,
        };
        (cell[29..] == MARK).then(|| Self {
            form,
            nonce: word(0),
            trial: word(24) as u32,
            sequence: word(8),
            block: word(16),
        })
    }
}
