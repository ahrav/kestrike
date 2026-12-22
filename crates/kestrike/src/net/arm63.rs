use std::cell::Cell;
use std::io::Write as _;
use std::sync::atomic::AtomicU64;

pub(crate) const FIELDS: usize = 15;
pub(crate) const MARKS: usize = FIELDS - 2;
pub(crate) const OWNER: usize = 0;
pub(crate) const CLIENT: usize = 1;

pub(crate) static GET63: AtomicU64 = AtomicU64::new(0);

pub(crate) fn write_rows(path: &str, data: &[u64], width: usize) {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).expect("the rows' file"));
    for row in data.chunks_exact(width) {
        let line: Vec<String> = row.iter().map(u64::to_string).collect();
        writeln!(out, "{}", line.join(" ")).expect("a row was written");
    }
}

const ENABLE: libc::c_ulong = 0x2400;
const DISABLE: libc::c_ulong = 0x2401;
const GROUP: libc::c_ulong = 1;

thread_local! {
    static FDS: [Cell<i32>; 4] = const { [const { Cell::new(-1) }; 4] };
}

fn open_one(flags: u64, leader: i32) -> i32 {
    let mut attr = [0u64; 14];
    attr[0] = 112 << 32;
    attr[1] = 1;
    attr[5] = flags;
    let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, leader, 0) };
    assert!(fd >= 0, "the kernel opened an instruction counter");
    fd as i32
}

pub(crate) fn open() {
    FDS.with(|fds| {
        for side in [OWNER, CLIENT] {
            let user = open_one(1 | 1 << 5 | 1 << 6, -1);
            let kernel = open_one(1 << 4 | 1 << 6, user);
            fds[2 * side].set(user);
            fds[2 * side + 1].set(kernel);
        }
    });
}

#[inline]
fn group(side: usize, request: libc::c_ulong) {
    FDS.with(|fds| {
        let fd = fds[2 * side].get();
        if fd >= 0 {
            unsafe { libc::ioctl(fd, request, GROUP) };
        }
    });
}

#[inline]
pub(crate) fn from(side: usize) {
    group(side, ENABLE);
}

#[inline]
pub(crate) fn to(side: usize) {
    group(side, DISABLE);
}

pub(crate) fn counts() -> [u64; 4] {
    FDS.with(|fds| {
        std::array::from_fn(|at| {
            let fd = fds[at].get();
            if fd < 0 {
                return 0;
            }
            let mut value = 0u64;
            let got = unsafe { libc::read(fd, (&raw mut value).cast(), 8) };
            assert_eq!(got, 8, "the counter was read");
            value
        })
    })
}

pub(crate) struct Rows {
    data: Vec<u64>,
    used: usize,
}

impl Rows {
    pub(crate) fn new(rows: usize) -> Self {
        Self { data: vec![1u64; rows * FIELDS], used: 0 }
    }

    #[inline]
    pub(crate) fn push(&mut self, row: [u64; FIELDS]) {
        if self.used + FIELDS <= self.data.len() {
            self.data[self.used..self.used + FIELDS].copy_from_slice(&row);
            self.used += FIELDS;
        }
    }

    pub(crate) fn write(&self, path: &str) {
        write_rows(path, &self.data[..self.used], FIELDS);
    }
}

#[inline(never)]
pub(crate) fn spin(rounds: u64, seed: u64) -> u64 {
    let mut x = seed | 1;
    for _ in 0..rounds {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
    }
    x
}

#[inline(never)]
pub(crate) fn touch(buffer: &[u8]) -> u64 {
    use std::arch::aarch64::{vdupq_n_u8, veorq_u8, vgetq_lane_u64, vld1q_u8, vreinterpretq_u64_u8};
    let buffer = std::hint::black_box(buffer);
    unsafe {
        let mut sum = vdupq_n_u8(0);
        for chunk in buffer.chunks_exact(16) {
            sum = veorq_u8(sum, vld1q_u8(chunk.as_ptr()));
        }
        vgetq_lane_u64(vreinterpretq_u64_u8(sum), 0)
    }
}
