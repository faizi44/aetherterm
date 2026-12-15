const MAX: usize = 32;

/// CSI/DCS numeric parameters, with colon-separated sub-parameters.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    values: [u16; MAX],
    /// Bit `i` set: value `i` is a sub-parameter of the value before it.
    sub: u32,
    len: usize,
    overflow: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self { values: [0; MAX], sub: 0, len: 0, overflow: false }
    }
}

impl Params {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Feeds one byte of `0-9`, `;` or `:`.
    pub fn feed(&mut self, byte: u8) {
        if self.len == 0 {
            self.len = 1;
        }
        match byte {
            b'0'..=b'9' if !self.overflow => {
                let v = &mut self.values[self.len - 1];
                *v = v.saturating_mul(10).saturating_add(u16::from(byte - b'0'));
            }
            b';' | b':' => {
                if self.len == MAX {
                    self.overflow = true;
                } else {
                    if byte == b':' {
                        self.sub |= 1 << self.len;
                    }
                    self.len += 1;
                }
            }
            _ => {}
        }
    }

    /// More parameters arrived than fit; the sequence should be ignored.
    pub fn overflowed(&self) -> bool {
        self.overflow
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The `i`th group's first value, or zero when absent.
    pub fn get(&self, i: usize) -> u16 {
        self.groups().nth(i).map_or(0, |g| g[0])
    }

    /// Like `get`, but zero and absent both mean `default`.
    pub fn get_or(&self, i: usize, default: u16) -> u16 {
        match self.get(i) {
            0 => default,
            v => v,
        }
    }

    /// Each group is a parameter followed by its sub-parameters.
    pub fn groups(&self) -> impl Iterator<Item = &[u16]> {
        let mut at = 0;
        std::iter::from_fn(move || {
            if at >= self.len {
                return None;
            }
            let start = at;
            at += 1;
            while at < self.len && self.sub >> at & 1 == 1 {
                at += 1;
            }
            Some(&self.values[start..at])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Params {
        let mut p = Params::default();
        s.bytes().for_each(|b| p.feed(b));
        p
    }

    #[test]
    fn groups_and_limits() {
        let p = parse("4:3;38:2::1:2:3;99999999");
        let groups: Vec<_> = p.groups().map(<[u16]>::to_vec).collect();
        assert_eq!(groups, [vec![4, 3], vec![38, 2, 0, 1, 2, 3], vec![u16::MAX]]);
        assert!(!p.overflowed());
        assert!(parse(&";".repeat(40)).overflowed());
        assert!(parse("").is_empty());
        assert_eq!(parse(";5").get_or(0, 1), 1);
    }
}
