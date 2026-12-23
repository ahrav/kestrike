//! `paths` reads the paths of one Rust symbol in the v0 mangling (`_R...`) or the legacy one
//! (`_ZN...E`): each path as its crate and its segments from the crate root, each with its namespace
//! tag. A legacy name gives one path: the crate is its first component, and the segments are the
//! components between the crate and the closing hash `h<16 hex digits>`. `paths` tags the final
//! segment `v`, if present, and each other segment `t`. `paths` returns `None` for an unrecognized
//! prefix or a path parsing failure.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Path {
    pub(super) crate_name: String,
    pub(super) segments: Vec<(char, String)>,
}

/// A v0 name nests its entries at most `NESTING` deep, and a legacy name holds at most `NESTING`
/// components, its crate and its hash included.
const NESTING: usize = 500;
const STEPS: usize = 1 << 16;
/// Each name walk may read up to `READ` bytes of identifier text, constant digits and base-62 numbers.
/// Repeated reads through backrefs count again. A legacy name's components hold at most `READ` bytes of
/// text in all.
const READ: usize = 1 << 20;

struct Walk<'s> {
    text: &'s [u8],
    at: usize,
    depth: usize,
    steps: usize,
    read: usize,
    paths: Vec<Path>,
}

pub(super) fn paths(symbol: &str) -> Option<Vec<Path>> {
    if let Some(rest) = symbol.strip_prefix("_R") {
        let mut walk = Walk {
            text: rest.as_bytes(),
            at: 0,
            depth: 0,
            steps: 0,
            read: 0,
            paths: Vec::new(),
        };
        while walk.peek()?.is_ascii_digit() {
            walk.at += 1;
        }
        let main = walk.path()?;
        if let Some(b'C' | b'B') = walk.peek() {
            let instantiating = walk.path()?;
            walk.paths.push(instantiating);
        }
        // The name ends behind its paths, or a vendor suffix opens there with `.` or `$`.
        if !matches!(walk.peek(), None | Some(b'.' | b'$')) {
            return None;
        }
        walk.paths.insert(0, main);
        return Some(walk.paths);
    }
    // `$LT$` encodes `<` in a legacy symbol.
    if symbol.contains("$LT$") {
        return None;
    }
    legacy(symbol).map(|path| vec![path])
}

fn legacy(symbol: &str) -> Option<Path> {
    let mut rest = symbol.strip_prefix("_ZN")?.as_bytes();
    let mut segments = Vec::new();
    let mut read: usize = 0;
    while *rest.first()? != b'E' {
        if segments.len() == NESTING {
            return None;
        }
        let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let length: usize = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
        read = read.checked_add(length).filter(|read| *read <= READ)?;
        let end = digits.checked_add(length)?;
        let name = rest.get(digits..end)?;
        segments.push(('t', String::from_utf8_lossy(name).into_owned()));
        rest = &rest[end..];
    }
    if rest != b"E" {
        return None;
    }
    let (_, hash) = segments.pop()?;
    let digits = hash.strip_prefix('h')?;
    if digits.len() != 16 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    if segments.is_empty() {
        return None;
    }
    let (_, crate_name) = segments.remove(0);
    if let Some((namespace, _)) = segments.last_mut() {
        *namespace = 'v';
    }
    Some(Path {
        crate_name,
        segments,
    })
}

impl Walk<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn base62(&mut self) -> Option<u64> {
        if self.eat(b'_') {
            self.charge(1)?;
            return Some(0);
        }
        let mut value: u64 = 0;
        loop {
            self.charge(1)?;
            let digit = match self.next()? {
                byte @ b'0'..=b'9' => byte - b'0',
                byte @ b'a'..=b'z' => byte - b'a' + 10,
                byte @ b'A'..=b'Z' => byte - b'A' + 36,
                b'_' => return value.checked_add(1),
                _ => return None,
            };
            value = value.checked_mul(62)?.checked_add(u64::from(digit))?;
        }
    }

    fn disambiguator(&mut self) -> Option<()> {
        if self.eat(b's') {
            self.base62()?;
        }
        Some(())
    }

    fn charge(&mut self, bytes: usize) -> Option<()> {
        self.read = self.read.checked_add(bytes)?;
        (self.read <= READ).then_some(())
    }
}

impl Walk<'_> {
    fn identifier(&mut self) -> Option<String> {
        self.disambiguator()?;
        self.undisambiguated()
    }

    fn undisambiguated(&mut self) -> Option<String> {
        // The `u` prefix marks a Punycode identifier.
        if self.peek()? == b'u' {
            return None;
        }
        let start = self.at;
        if !self.eat(b'0') {
            while self.peek()?.is_ascii_digit() {
                self.at += 1;
            }
        }
        let digits = std::str::from_utf8(&self.text[start..self.at]).ok()?;
        let length: usize = digits.parse().ok()?;
        self.eat(b'_');
        let end = self.at.checked_add(length)?;
        let bytes = self.text.get(self.at..end)?;
        self.at = end;
        self.charge(length)?;
        let name = String::from_utf8_lossy(bytes).into_owned();
        Some(name)
    }

    fn backref<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let opened = self.at.checked_sub(1)?;
        let target = usize::try_from(self.base62()?).ok()?;
        if target >= opened {
            return None;
        }
        let back = std::mem::replace(&mut self.at, target);
        let read = read(self);
        self.at = back;
        read
    }

    fn nested<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.steps += 1;
        if self.steps > STEPS || self.depth >= NESTING {
            return None;
        }
        self.depth += 1;
        let read = read(self);
        self.depth -= 1;
        read
    }

    fn path(&mut self) -> Option<Path> {
        self.nested(Self::path_entry)
    }

    fn path_entry(&mut self) -> Option<Path> {
        let path = match self.next()? {
            b'C' => Path {
                crate_name: self.identifier()?,
                segments: Vec::new(),
            },
            b'M' => {
                self.disambiguator()?;
                let mut path = self.path()?;
                self.ty()?;
                path.segments.push(('i', String::new()));
                path
            }
            b'X' => {
                self.disambiguator()?;
                let mut path = self.path()?;
                self.ty()?;
                let named = self.path()?;
                self.paths.push(named);
                path.segments.push(('i', String::new()));
                path
            }
            b'Y' => {
                self.ty()?;
                self.path()?
            }
            b'N' => {
                let namespace = char::from(self.next()?);
                let mut path = self.path()?;
                let name = self.identifier()?;
                path.segments.push((namespace, name));
                path
            }
            b'I' => {
                let path = self.path()?;
                while !self.eat(b'E') {
                    self.generic()?;
                }
                path
            }
            b'B' => self.backref(Self::path)?,
            _ => return None,
        };
        Some(path)
    }

    fn generic(&mut self) -> Option<()> {
        match self.peek()? {
            b'L' => {
                self.at += 1;
                self.base62().map(|_| ())
            }
            b'K' => {
                self.at += 1;
                self.constant()
            }
            _ => self.ty(),
        }
    }
}

impl Walk<'_> {
    fn ty(&mut self) -> Option<()> {
        self.nested(Self::ty_entry)
    }

    fn ty_entry(&mut self) -> Option<()> {
        match self.peek()? {
            b'a'..=b'z' => {
                self.at += 1;
                Some(())
            }
            b'C' | b'M' | b'X' | b'Y' | b'N' | b'I' => {
                let path = self.path()?;
                self.paths.push(path);
                Some(())
            }
            _ => self.composite(),
        }
    }

    fn composite(&mut self) -> Option<()> {
        match self.next()? {
            b'A' => {
                self.ty()?;
                self.constant()
            }
            b'S' | b'P' | b'O' => self.ty(),
            b'R' | b'Q' => {
                if self.eat(b'L') {
                    self.base62()?;
                }
                self.ty()
            }
            b'F' => self.signature(),
            b'D' => {
                self.bounds()?;
                self.eat(b'L').then_some(())?;
                self.base62().map(|_| ())
            }
            b'T' => {
                while !self.eat(b'E') {
                    self.ty()?;
                }
                Some(())
            }
            b'B' => self.backref(Self::ty),
            _ => None,
        }
    }

    fn binder(&mut self) -> Option<()> {
        if self.eat(b'G') {
            self.base62()?;
        }
        Some(())
    }

    fn signature(&mut self) -> Option<()> {
        self.binder()?;
        self.eat(b'U');
        if self.eat(b'K') && !self.eat(b'C') {
            self.undisambiguated()?;
        }
        while !self.eat(b'E') {
            self.ty()?;
        }
        self.ty()
    }

    fn bounds(&mut self) -> Option<()> {
        self.binder()?;
        while !self.eat(b'E') {
            let path = self.path()?;
            self.paths.push(path);
            while self.eat(b'p') {
                self.undisambiguated()?;
                self.ty()?;
            }
        }
        Some(())
    }

    fn constant(&mut self) -> Option<()> {
        self.nested(Self::constant_entry)
    }

    fn constant_entry(&mut self) -> Option<()> {
        match self.peek()? {
            b'p' => {
                self.at += 1;
                Some(())
            }
            b'B' => {
                self.at += 1;
                self.backref(Self::constant)
            }
            _ => {
                self.ty()?;
                self.eat(b'n');
                let digits = self.at;
                while self.peek()?.is_ascii_hexdigit() {
                    self.at += 1;
                }
                self.charge(self.at - digits)?;
                self.eat(b'_').then_some(())
            }
        }
    }
}
