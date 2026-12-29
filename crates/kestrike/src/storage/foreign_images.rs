//! First-format fixtures model another owner's writes to a volume.

use super::recovery::Slot;
use super::seeded::SplitMix64;

/// `Held` gives the expected result of a first format over the image under a 4,096-byte unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// The pattern lies in this 4,096-byte block of this slot.
    Pattern(Slot, u32),
    Signature,
    Formats,
}

pub(crate) struct Image {
    pub(crate) name: String,
    pub(crate) held: Held,
    runs: Vec<(usize, Vec<u8>)>,
}

impl Image {
    fn new(name: &str, held: Held) -> Self {
        Self {
            name: name.to_owned(),
            held,
            runs: Vec::new(),
        }
    }

    fn zeros(self, at: usize, len: usize) -> Self {
        self.put(at, &vec![0; len])
    }

    fn put(mut self, at: usize, bytes: &[u8]) -> Self {
        self.runs.push((at, bytes.to_vec()));
        self
    }

    fn le(self, at: usize, value: u64, width: usize) -> Self {
        self.put(at, &value.to_le_bytes()[..width])
    }

    fn be(self, at: usize, value: u64, width: usize) -> Self {
        self.put(at, &value.to_be_bytes()[8 - width..])
    }

    fn words(self, at: usize, len: usize, seed: u64) -> Self {
        self.put(at, &words(len, seed))
    }

    /// Later runs overwrite earlier runs where they overlap.
    pub(crate) fn written(&self, media: &mut [u8]) {
        for (at, bytes) in &self.runs {
            media[*at..*at + bytes.len()].copy_from_slice(bytes);
        }
    }

    pub(crate) fn held_at(mut self, slot: Slot, block: u32) -> Self {
        self.held = Held::Pattern(slot, block);
        self
    }

    pub(crate) fn moved(mut self, by: usize) -> Self {
        for run in &mut self.runs {
            run.0 += by;
        }
        self
    }
}

fn words(len: usize, seed: u64) -> Vec<u8> {
    let mut draw = SplitMix64::new(seed);
    let mut bytes = Vec::with_capacity(len + 8);
    while bytes.len() < len {
        bytes.extend_from_slice(&draw.next_u64().to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

const A0: Held = Held::Pattern(Slot::A, 0);

const PROSE: &str = "The harbour master walked the length of the quay each morning before the boats came in, \
    and he wrote the tide and the wind into a ledger that his father had kept before him. Nobody asked him \
    for the figures, and he never offered them, but the ledger grew by a page a week for forty years. ";

pub(crate) fn prose(len: usize) -> Vec<u8> {
    PROSE.bytes().cycle().take(len).collect()
}

fn ext4(name: &str, log_block: u64) -> Image {
    let block = 1024_usize << log_block;
    let table = if log_block == 0 { 2 * block } else { block };
    Image::new(name, A0)
        .zeros(0, 8192)
        .le(1024, 65_536, 4)
        .le(1028, 262_144, 4)
        .le(1032, 13_107, 4)
        .le(1036, 249_189, 4)
        .le(1040, 65_525, 4)
        .le(1044, u64::from(log_block == 0), 4)
        .le(1048, log_block, 4)
        .le(1052, log_block, 4)
        .le(1056, 8192 << log_block, 4)
        .le(1060, 8192 << log_block, 4)
        .le(1064, 8192, 4)
        .le(1072, 0x6769_3A51, 4)
        .le(1078, 0xFFFF, 2)
        .put(1080, &[0x53, 0xEF, 1, 0, 1, 0])
        .le(1088, 0x6769_3A51, 4)
        .le(1100, 1, 4)
        .le(1108, 11, 4)
        .le(1112, 256, 2)
        .le(1116, 0x3C, 4)
        .le(1120, 0x2C2, 4)
        .le(1124, 0x46B, 4)
        .words(1128, 16, 0xE4)
        .le(table, 1 + 64, 4)
        .le(table + 4, 2 + 64, 4)
        .le(table + 8, 3 + 64, 4)
        .le(table + 12, 31_000, 2)
        .le(table + 14, 8181, 2)
        .le(table + 16, 2, 2)
        .le(table + 30, 0x7A31, 2)
}

fn xfs(name: &str, sector: usize) -> Image {
    let group = |image: Image, at: usize, magic: &[u8]| {
        (image.put(at, magic).be(at + 4, 1, 4).be(at + 12, 65_536, 4))
            .be(at + 16, 1, 4)
            .be(at + 20, 2, 4)
            .be(at + 28, 1, 4)
            .be(at + 32, 1, 4)
    };
    let image = Image::new(name, A0)
        .zeros(0, (4 * sector).max(4096) + 4096)
        .put(0, b"XFSB")
        .be(4, 4096, 4)
        .be(8, 262_144, 8)
        .words(32, 16, 0xF5)
        .be(48, 131_078, 8)
        .be(56, 128, 8)
        .be(64, 129, 8)
        .be(72, 130, 8)
        .be(80, 1, 4)
        .be(84, 65_536, 4)
        .be(88, 4, 4)
        .be(96, 2560, 4)
        .be(100, 0xB4A5, 2)
        .be(102, sector as u64, 2)
        .be(104, 512, 2)
        .be(106, 8, 2)
        .put(
            120,
            &[12, sector.trailing_zeros() as u8, 9, 3, 16, 0, 0, 25],
        )
        .be(128, 64, 8)
        .be(136, 61, 8)
        .be(144, 259_568, 8);
    let image = group(image, sector, b"XAGF");
    let image = group(image, 2 * sector, b"XAGI").put(2 * sector + 40, &[0xFF; 256]);
    let list = 3 * sector;
    let image = (image.put(list, b"XAFL").words(list + 8, 16, 0xF5))
        .put(list + 36, &[0xFF; 476])
        .be(list + 36, 4, 4)
        .be(list + 40, 5, 4);
    let root = (4 * sector).max(4096);
    (image.put(root, b"AB3B").be(root + 6, 1, 2))
        .put(root + 8, &[0xFF; 8])
        .be(root + 56, 6, 4)
        .be(root + 60, 65_530, 4)
}

fn swap() -> Image {
    Image::new("a swap area", A0)
        .zeros(0, 4096)
        .le(1024, 1, 4)
        .le(1028, 262_143, 4)
        .words(1036, 16, 0x5A)
        .put(4086, b"SWAPSPACE2")
}

const LINUX_DATA: [u8; 16] = [
    0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4,
];

fn gpt(name: &str, boot_code_kept: bool) -> Image {
    let image = Image::new(name, A0);
    let image = match boot_code_kept {
        true => image.zeros(440, 72),
        false => image.zeros(0, 512),
    };
    (image.put(446, &[0, 0, 2, 0, 0xEE, 0xFF, 0xFF, 0xFF]))
        .le(454, 1, 4)
        .le(458, 0x1F_FFFF, 4)
        .put(510, &[0x55, 0xAA])
        .zeros(512, 512 + 16_384)
        .put(512, b"EFI PART\x00\x00\x01\x00\x5C\x00\x00\x00")
        .words(528, 4, 0x61)
        .le(536, 1, 8)
        .le(544, 0x1F_FFFF, 8)
        .le(552, 2048, 8)
        .le(560, 0x1F_FFDE, 8)
        .words(568, 16, 0x62)
        .le(584, 2, 8)
        .le(592, 128, 4)
        .le(596, 128, 4)
        .words(600, 4, 0x63)
        .put(1024, &LINUX_DATA)
        .words(1040, 16, 0x64)
        .le(1056, 2048, 8)
        .le(1064, 0x1F_F7FF, 8)
}

fn mbr_entries(image: Image, entries: usize) -> Image {
    let mut image = image
        .words(440, 4, 0x4D)
        .zeros(444, 66)
        .put(510, &[0x55, 0xAA]);
    for entry in 0..entries {
        let at = 446 + 16 * entry;
        let first: &[u8] = if entry == 0 {
            &[0x20, 0x21, 0]
        } else {
            &[0xFE, 0xFF, 0xFF]
        };
        image = (image
            .put(at + 1, first)
            .put(at + 4, &[0x83, 0xFE, 0xFF, 0xFF]))
        .le(at + 8, 2048 + 0x20_0000 * entry as u64, 4)
        .le(at + 12, 0x20_0000, 4);
    }
    image
}

pub(crate) fn mbr(entries: usize) -> Image {
    let name = format!("an MBR of {entries} partitions over kept boot code");
    mbr_entries(Image::new(&name, A0), entries)
}

fn luks1() -> Image {
    let mut image = Image::new("a LUKS1 header", A0)
        .zeros(0, 4096)
        .put(0, b"LUKS\xBA\xBE\x00\x01aes")
        .put(40, b"xts-plain64")
        .put(72, b"sha256")
        .be(104, 4096, 4)
        .be(108, 64, 4)
        .words(112, 52, 0x71)
        .be(164, 105_263, 4)
        .put(168, b"5f2c8a1e-3b7d-4c60-9a41-d2e6f0b1c7a9");
    for slot in 0..8 {
        let at = 208 + 48 * slot;
        let active: u64 = if slot == 0 { 0x00AC_71F3 } else { 0x0000_DEAD };
        image = image
            .be(at, active, 4)
            .be(at + 40, 8 + 512 * slot as u64, 4)
            .be(at + 44, 4000, 4);
        if slot == 0 {
            image = image.be(at + 4, 1_684_204, 4).words(at + 8, 32, 0x72);
        }
    }
    image
}

fn luks2() -> Image {
    let json = "{\"keyslots\":{\"0\":{\"type\":\"luks2\",\"key_size\":64,\"af\":{\"type\":\"luks1\",\"stripes\":4000,\
        \"hash\":\"sha256\"},\"area\":{\"type\":\"raw\",\"offset\":\"32768\",\"size\":\"258048\",\"encryption\":\
        \"aes-xts-plain64\",\"key_size\":64},\"kdf\":{\"type\":\"argon2id\",\"time\":4,\"memory\":1048576,\"cpus\":4,\
        \"salt\":\"kq1Yx0m3Zb7c2Rt9Lw5pVd8sNf4hJg6aUe1oTi3yQzE=\"}}},\"tokens\":{},\"segments\":{\"0\":{\"type\":\
        \"crypt\",\"offset\":\"16777216\",\"size\":\"dynamic\",\"iv_tweak\":\"0\",\"encryption\":\"aes-xts-plain64\",\
        \"sector_size\":512}},\"digests\":{\"0\":{\"type\":\"pbkdf2\",\"keyslots\":[\"0\"],\"segments\":[\"0\"],\
        \"hash\":\"sha256\",\"iterations\":105263}},\"config\":{\"json_size\":\"12288\",\"keyslots_size\":\"16744448\"}}";
    Image::new("a LUKS2 header", A0)
        .zeros(0, 16_384)
        .put(0, b"LUKS\xBA\xBE\x00\x02")
        .be(8, 16_384, 8)
        .be(16, 3, 8)
        .put(72, b"sha256")
        .words(104, 64, 0x73)
        .put(168, b"5f2c8a1e-3b7d-4c60-9a41-d2e6f0b1c7a9")
        .words(448, 64, 0x74)
        .put(4096, json.as_bytes())
}

const BOOT_MESSAGE: &[u8] = b"This is not a bootable disk.  Please insert a bootable floppy and\r\npress any key to try again ... \r\n";

fn fat(name: &str, wide: bool) -> Image {
    let image = Image::new(name, A0).zeros(0, 8192).put(3, b"mkfs.fat");
    let image = (image.le(11, 512, 2).put(13, &[8]).put(21, &[0xF8]))
        .le(24, 63, 2)
        .le(26, 255, 2)
        .le(32, 0x20_0000, 4)
        .put(510, &[0x55, 0xAA]);
    if !wide {
        return (image.put(0, &[0xEB, 0x3C, 0x90]).le(14, 4, 2).put(16, &[2]))
            .le(17, 512, 2)
            .le(22, 256, 2)
            .put(36, &[0x80, 0, 0x29, 0x5A, 0x1C, 0x7E, 0x33])
            .put(43, b"NO NAME    FAT16   ")
            .put(62, BOOT_MESSAGE)
            .put(2048, &[0xF8, 0xFF, 0xFF, 0xFF]);
    }
    let boot = |image: Image, at: usize| {
        (image
            .put(at, &[0xEB, 0x58, 0x90])
            .le(at + 14, 32, 2)
            .put(at + 16, &[2]))
        .le(at + 36, 2044, 4)
        .le(at + 44, 2, 4)
        .le(at + 48, 1, 2)
        .le(at + 50, 6, 2)
        .put(at + 64, &[0x80, 0, 0x29, 0x5A, 0x1C, 0x7E, 0x33])
        .put(at + 71, b"NO NAME    FAT32   ")
        .put(at + 90, BOOT_MESSAGE)
        .put(at + 510, &[0x55, 0xAA])
        .put(at + 512, b"RRaA")
        .put(at + 512 + 484, b"rrAa")
        .le(at + 512 + 488, 261_627, 4)
        .le(at + 512 + 492, 2, 4)
        .put(at + 512 + 510, &[0x55, 0xAA])
    };
    let image = boot(image, 0).put(3072 + 3, b"mkfs.fat");
    let image = (image
        .le(3072 + 11, 512, 2)
        .put(3072 + 13, &[8])
        .put(3072 + 21, &[0xF8]))
    .le(3072 + 32, 0x20_0000, 4);
    boot(image, 3072)
}

fn minix() -> Image {
    let map = |image: Image, at: usize, used: usize| {
        (image.put(at, &[0xFF; 1024]).zeros(at, 96)).put(at, &vec![0xFF; used / 8])
    };
    let image = Image::new("a minix file system", A0)
        .zeros(0, 512)
        .zeros(1024, 1024)
        .le(1024, 736, 2)
        .le(1026, 2048, 2)
        .le(1028, 1, 2)
        .le(1030, 1, 2)
        .le(1032, 28, 2)
        .le(1036, 0x1008_1C00, 4)
        .le(1040, 0x138F, 2)
        .le(1042, 1, 2);
    let image = map(map(image, 2048, 16), 3072, 32);
    (image.zeros(4096, 4096).le(4096, 0x41ED, 2).le(4100, 64, 4))
        .le(4104, 0x6769_3A51, 4)
        .put(4109, &[2])
        .le(4110, 28, 2)
}

fn tar_header(image: Image, at: usize, name: &[u8], kind: u8, size: &[u8; 11]) -> Image {
    (image
        .zeros(at, 512)
        .put(at, name)
        .put(at + 100, b"0000755\x000001750\x000001750\x00"))
    .put(at + 124, size)
    .put(at + 136, b"14732364521\x00011745\x00 ")
    .put(at + 156, &[kind])
    .put(at + 257, b"ustar  \x00operator")
    .put(at + 297, b"operator")
}

fn tar() -> Image {
    let image = Image::new("a tar archive", A0);
    let image = tar_header(image, 0, b"payload/", b'5', b"00000000000");
    tar_header(image, 512, b"payload/ledger.txt", b'0', b"00000017500")
        .put(1024, &prose(8000))
        .zeros(9024, 192)
}

fn sqlite() -> Image {
    let table = b"CREATE TABLE ledger(day INTEGER PRIMARY KEY, tide REAL, wind TEXT)";
    let mut image = Image::new("an SQLite database", A0)
        .zeros(0, 8192)
        .put(0, b"SQLite format 3\x00")
        .be(16, 4096, 2)
        .put(18, &[1, 1, 0, 64, 32, 32])
        .be(24, 3, 4)
        .be(28, 2, 4)
        .be(44, 4, 4)
        .be(56, 1, 4)
        .be(92, 3, 4)
        .be(96, 3_045_001, 4)
        .put(100, &[0x0D, 0, 0, 0, 1, 0x0F, 0xB0, 0])
        .be(108, 0x0FB0, 2)
        .put(4016, &[0x4E, 1, 6, 0x17, 0x19, 0x19, 1, 0x81, 0x11])
        .put(4025, b"tableledgerledger\x02")
        .put(4043, table)
        .put(4096, &[0x0D, 0, 0, 0, 24, 0x0D, 0x30, 0]);
    for row in 0..24_usize {
        let at = 4096 + 4096 - 30 * (row + 1);
        image = (image.be(4104 + 2 * row, (at - 4096) as u64, 2))
            .put(at, &[28, row as u8 + 1, 4, 0, 7, 0x1F])
            .words(at + 6, 8, 0x90 + row as u64)
            .put(at + 14, b"south-westerly  ");
    }
    image
}

fn gdbm() -> Image {
    let mut image = Image::new("a gdbm database", A0)
        .zeros(0, 4096)
        .le(0, 0x1357_9ACF, 4)
        .le(4, 4096, 4)
        .le(8, 4096, 8)
        .le(16, 4096, 4)
        .le(20, 9, 4)
        .le(24, 4096, 4)
        .le(28, 170, 4)
        .le(32, 12_288, 8);
    for entry in 0..512 {
        image = image.le(4096 + 8 * entry, 8192, 8);
    }
    image
}

fn elf() -> Image {
    let mut image = Image::new("an ELF binary", A0)
        .zeros(0, 8192)
        .put(0, b"\x7FELF\x02\x01\x01")
        .put(16, &[3, 0, 0xB7, 0, 1, 0, 0, 0])
        .le(24, 0x2_3A40, 8)
        .le(32, 64, 8)
        .le(40, 0x9_41C8, 8)
        .put(52, &[64, 0, 56, 0, 9, 0, 64, 0, 28, 0, 27, 0]);
    for (header, kind) in [6_u64, 3, 1, 1, 2, 4, 0x6474_E550, 0x6474_E551, 0x6474_E552]
        .into_iter()
        .enumerate()
    {
        let at = 64 + 56 * header;
        image = (image.le(at, kind, 4).le(at + 4, 4 + header as u64 % 3, 4))
            .le(at + 8, 0x238 * header as u64, 8)
            .le(at + 16, 0x238 * header as u64, 8)
            .le(at + 24, 0x238 * header as u64, 8)
            .le(at + 32, 0x1F8 + 8 * header as u64, 8)
            .le(at + 40, 0x1F8 + 8 * header as u64, 8)
            .le(at + 48, if kind == 1 { 0x1_0000 } else { 8 }, 8);
    }
    for symbol in 0..160_u64 {
        let at = 4096 + 24 * symbol as usize;
        image = (image.le(at, 1 + 17 * symbol, 4).put(at + 4, &[0x12]))
            .le(at + 8, 0x2_0000 + 0x40 * symbol, 8)
            .le(at + 16, 0x40, 8);
    }
    image.put(0x238, b"/lib/ld-linux-aarch64.so.1\x00")
}

fn table_text() -> Image {
    let mut text = String::new();
    for (day, tide, wind) in [
        ("day", "tide", "wind"),
        ("1", "2.41", "SW"),
        ("2", "2.38", "W"),
    ]
    .into_iter()
    .cycle()
    .take(5)
    {
        text += &format!("{day:<8}{tide:>16}{wind:>24}\n");
    }
    Image::new("200 bytes of a table in text", A0).put(0, &text.as_bytes()[..200])
}

pub(crate) fn base64(len: usize) -> Vec<u8> {
    const SYMBOLS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = Vec::with_capacity(len + 77);
    for line in words(len, 0xB6).chunks(57) {
        for group in line.chunks(3) {
            let bits = group
                .iter()
                .fold(0_u32, |bits, &byte| bits << 8 | u32::from(byte))
                << (8 * (3 - group.len()));
            let symbols = (0..4).map(|at| SYMBOLS[(bits >> (18 - 6 * at)) as usize & 63]);
            text.extend(symbols);
        }
        text.push(b'\n');
    }
    text.truncate(len);
    text
}

fn bzip2() -> Image {
    Image::new("a bzip2 stream of a tar archive", A0)
        .put(0, b"BZh91AY&SY")
        .words(10, 46, 0xB2)
        .zeros(56, 132)
        .words(188, 16_196, 0xB3)
}

fn stream(name: &str, head: &[u8], seed: u64) -> Image {
    Image::new(name, Held::Formats)
        .put(0, head)
        .words(head.len(), 32_768 - head.len(), seed)
}

fn raid_member() -> Image {
    let mut image = Image::new(
        "a software RAID member behind a zero block",
        Held::Pattern(Slot::B, 0),
    )
    .zeros(0, 4096)
    .zeros(4096, 512)
    .put(4096, &[0xFC, 0x4E, 0x2B, 0xA9, 1, 0, 0, 0, 1])
    .words(4112, 16, 0xD1)
    .put(4128, b"host:0")
    .le(4160, 0x6769_3A51, 8)
    .le(4168, 1, 4)
    .le(4176, 0x1F_F000, 8)
    .le(4188, 2, 4)
    .le(4192, 8, 4)
    .le(4224, 4096, 8)
    .le(4232, 0x1F_F000, 8)
    .le(4240, 8, 8)
    .words(4264, 16, 0xD2)
    .le(4288, 0x6769_3A51, 8)
    .le(4296, 17, 8)
    .put(4304, &[0xFF; 8])
    .words(4312, 4, 0xD3)
    .le(4316, 128, 4);
    for role in 2..128 {
        image = image.put(4352 + 2 * role, &[0xFE, 0xFF]);
    }
    (image.le(4354, 1, 2).zeros(8192, 256).put(8192, b"bitm"))
        .le(8196, 4, 4)
        .words(8200, 16, 0xD1)
        .le(8216, 17, 8)
        .le(8232, 0x1F_F000, 8)
        .le(8244, 0x400_0000, 4)
        .le(8248, 5, 4)
        .put(8448, &[0xFF; 64])
}

fn iso() -> Image {
    let descriptor = |image: Image, at: usize, kind: u8| {
        image
            .zeros(at, 2048)
            .put(at, &[kind])
            .put(at + 1, b"CD001\x01")
    };
    let image = descriptor(
        Image::new("an ISO 9660 image", Held::Formats).zeros(0, 32_768),
        32_768,
        1,
    );
    let image = (image
        .put(32_768 + 8, &[b' '; 64])
        .put(32_768 + 40, b"KESTRIKE_ISO"))
    .le(32_768 + 80, 1024, 4)
    .be(32_768 + 84, 1024, 4)
    .put(32_768 + 120, &[1, 0, 0, 1, 1, 0, 0, 1, 0, 8, 8, 0]);
    descriptor(image, 34_816, 0xFF)
}

fn zip() -> Image {
    let mut head = b"PK\x03\x04\x14\x00\x00\x00\x08\x00\x21\x6A\x9A\x5B".to_vec();
    head.extend_from_slice(&words(4, 0x21));
    head.extend_from_slice(&[
        0x3A, 0x9F, 0x01, 0x00, 0x00, 0x00, 0x10, 0x00, 0x0A, 0x00, 0x1C, 0x00,
    ]);
    head.extend_from_slice(b"ledger.txtUT\x09\x00\x03");
    head.extend_from_slice(&words(8, 0x22));
    head.extend_from_slice(b"ux\x0B\x00\x01\x04\xE8\x03\x00\x00\x04\xE8\x03\x00\x00");
    stream("a zip archive of one file", &head, 0x23)
}

pub(crate) fn images(unit: usize) -> Vec<Image> {
    let signature =
        |name: &str, at: usize, bytes: &[u8]| Image::new(name, Held::Signature).put(at, bytes);
    let raid = match unit {
        4096 => raid_member(),
        _ => raid_member().held_at(Slot::A, 1),
    };
    vec![
        ext4("ext4 with 1,024-byte blocks", 0),
        ext4("ext4 with 2,048-byte blocks", 1),
        ext4("ext4 with 4,096-byte blocks", 2),
        ext4("ext4 with 4,096-byte blocks and discard", 2),
        xfs("XFS with 512-byte sectors", 512),
        xfs("XFS with 4,096-byte sectors", 4096),
        swap(),
        gpt("a GPT that sfdisk writes", true),
        gpt("a GPT that parted writes", false),
        gpt("a GPT that fdisk writes", true),
        gpt("a GPT that sgdisk writes", true),
        mbr(1),
        mbr_entries(Image::new("an MBR that fdisk writes", A0).zeros(0, 512), 1),
        mbr_entries(
            Image::new("an MBR that parted writes", A0).zeros(0, 8192),
            1,
        ),
        luks1(),
        luks2(),
        fat("FAT16", false),
        fat("FAT32", true),
        minix(),
        tar(),
        sqlite(),
        gdbm(),
        Image::new("a text file", A0).put(0, &prose(65_536)),
        elf(),
        table_text(),
        Image::new("base64 text", A0).put(0, &base64(65_536)),
        bzip2(),
        stream(
            "gzip of a tar archive",
            &[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3],
            0x11,
        ),
        stream(
            "gzip of a text file",
            b"\x1F\x8B\x08\x08\x51\x3A\x69\x67\x00\x03ledger.txt\x00",
            0x12,
        ),
        stream(
            "gzip of an ELF binary",
            b"\x1F\x8B\x08\x08\x51\x3A\x69\x67\x00\x03prog\x00",
            0x13,
        ),
        stream("zstd", &[0x28, 0xB5, 0x2F, 0xFD, 0x64, 0x00, 0x10], 0x14),
        stream(
            "zstd with a long window",
            &[0x28, 0xB5, 0x2F, 0xFD, 0xA4, 0, 0, 0x10, 0, 0, 0, 0, 0],
            0x15,
        ),
        stream(
            "xz",
            b"\xFD7zXZ\x00\x00\x04\xE6\xD6\xB4\x46\x02\x00\x21\x01\x16\x00\x00\x00\x74\x2F\xE5\xA3",
            0x16,
        ),
        zip(),
        stream("openssl enc with its salt header", b"Salted__", 0x17),
        stream("a cipher stream with no header", &[], 0x18),
        Image::new("seeded bytes alone", Held::Formats),
        mbr(2),
        mbr(3),
        mbr(4),
        raid,
        iso(),
        Image::new("100 bytes of prose", Held::Formats).put(0, &prose(100)),
        Image::new("200 bytes of prose", A0).put(0, &prose(200)),
        signature("Btrfs", 65_536 + 64, b"_BHRfS_M"),
        signature(
            "a ZFS label's name-value list",
            16_384,
            &[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        ),
        signature(
            "a ZFS uberblock",
            131_072 + 4 * 1024,
            &[0x0C, 0xB1, 0xBA, 0, 0, 0, 0, 0],
        ),
    ]
}

fn most(bytes: &[u8]) -> usize {
    let count = |value: u8| bytes.iter().filter(|&&byte| byte == value).count();
    (0..=255).map(count).max().unwrap_or(0)
}

pub(crate) fn host_pages() -> [(&'static str, Vec<u8>); 4] {
    const PAGE: usize = 4096;
    let mut symbols = vec![0; 3 * PAGE];
    elf().written(&mut symbols);
    [
        ("text", prose(PAGE)),
        (
            "a table of small numbers",
            symbols.split_off(PAGE)[..PAGE].to_vec(),
        ),
        ("random bytes", words(PAGE, 0x4057)),
        ("zeros", vec![0; PAGE]),
    ]
}

pub(crate) fn dense_heads(unit: usize) -> Vec<Image> {
    let mut images = Vec::new();
    for slot in [Slot::A, Slot::B] {
        let at = slot.block() as usize * unit;
        for sectors in 1..=7 {
            let blank = |what: &str, held: Held| {
                let name = format!("{sectors} sectors of {what} at slot {slot:?}, then zeros");
                Image::new(&name, held).zeros(0, 2 * unit)
            };
            let seed = 0xD0 + 8 * at as u64 + sectors as u64;
            images.push(blank("seeded words", Held::Formats).words(at, sectors * 512, seed));
            let text = base64(sectors * 512);
            let held = match most(&text) > 64 || text.chunks(512).any(|sector| most(sector) > 24) {
                true => Held::Pattern(slot, 0),
                false => Held::Formats,
            };
            images.push(blank("base64 text", held).put(at, &text));
        }
    }
    let boot = Image::new("seeded boot code with four partitions, then zeros", A0)
        .zeros(0, 2 * unit)
        .words(0, 440, 0xB0);
    images.push(mbr_entries(boot, 4));
    images
}
