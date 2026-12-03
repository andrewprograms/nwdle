//! NWD encrypted compression-settings envelope (little-endian Blowfish blocks).
use crate::{Result, binary::inflate_exact};
use std::sync::LazyLock;
const INITIAL_STATE: &[u8; (18 + 4 * 256) * 4] =
    include_bytes!(concat!(env!("OUT_DIR"), "/blowfish-seed.bin"));
struct Cipher {
    p: [u32; 18],
    s: [[u32; 256]; 4],
}
impl Cipher {
    fn pair(&self, mut l: u32, mut r: u32, decrypt: bool) -> (u32, u32) {
        for i in 0..16 {
            l ^= self.p[if decrypt { 17 - i } else { i }];
            let [a, b, c, d] = l.to_be_bytes();
            r ^= (self.s[0][a as usize].wrapping_add(self.s[1][b as usize])
                ^ self.s[2][c as usize])
                .wrapping_add(self.s[3][d as usize]);
            std::mem::swap(&mut l, &mut r);
        }
        (
            r ^ self.p[if decrypt { 0 } else { 17 }],
            l ^ self.p[if decrypt { 1 } else { 16 }],
        )
    }
    fn new() -> Self {
        let key = [
            0x20, 0xd9, 0xaf, 0xe0, 0x80, 0xf1, 0x17, 0x52, 0xde, 0x9d, 0xd9, 0x12, 0x43, 0xde,
            0x1a, 0x98, 0x58, 0x1e, 0x2d, 0xb0, 0x4d, 0x78, 0x2f, 0xe4, 0x69, 0x21, 0x8e, 0x52,
            0xd7, 0x05, 0x1f, 0x07,
        ];
        let words = INITIAL_STATE.as_chunks::<4>().0;
        let word = |i: usize| u32::from_be_bytes(words[i]);
        let mut c = Self {
            p: std::array::from_fn(word),
            s: std::array::from_fn(|row| std::array::from_fn(|col| word(18 + 256 * row + col))),
        };
        for (i, v) in c.p.iter_mut().enumerate() {
            *v ^= u32::from_be_bytes(std::array::from_fn(|b| key[(i * 4 + b) % key.len()]));
        }
        let mut pair = (0, 0);
        for i in (0..18 + 4 * 256).step_by(2) {
            pair = c.pair(pair.0, pair.1, false);
            let target = if i < 18 {
                &mut c.p[i..]
            } else {
                &mut c.s[(i - 18) / 256][(i - 18) % 256..]
            };
            target[..2].copy_from_slice(&[pair.0, pair.1]);
        }
        c
    }
}
pub(crate) fn settings(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    static C: LazyLock<Cipher> = LazyLock::new(Cipher::new);
    check!(
        !data.is_empty() && data.len().is_multiple_of(8),
        "invalid cipher envelope"
    );
    let pair = |b: &[u8]| {
        C.pair(
            u32::from_le_bytes(b[..4].try_into().unwrap()),
            u32::from_le_bytes(b[4..8].try_into().unwrap()),
            true,
        )
    };
    let mut pos = 0;
    let mut out = Vec::new();
    while pos < data.len() {
        let (n, sum) = pair(&data[pos..pos + 8]);
        pos += 8;
        let n = n as usize;
        let padded = n.next_multiple_of(8);
        check!(
            n > 0 && padded <= data.len() - pos && n <= limit - out.len(),
            "invalid cipher segment"
        );
        let start = out.len();
        for b in data[pos..pos + padded].as_chunks::<8>().0 {
            let (a, d) = pair(b);
            out.extend(a.to_le_bytes());
            out.extend(d.to_le_bytes());
        }
        out.truncate(start + n);
        pos += padded;
        let (mut a, mut b) = (1u32, 0u32);
        for &v in &out[start..] {
            a = (a + v as u32) % 65521;
            b = (b + a) % 65521;
        }
        check!(sum == (b << 16 | a), "cipher checksum mismatch");
    }
    inflate_exact(&out, limit)
}

#[cfg(test)]
mod tests {
    #[test]
    fn decrypts_synthetic_compression_settings() {
        // A synthetic zlib stream encrypted independently, with NWD's word order.
        let envelope = [
            0xb2, 0x26, 0xad, 0x18, 0x7e, 0x0a, 0x3e, 0x97, 0x0c, 0x55, 0xc4, 0x4f, 0xee, 0x84,
            0xde, 0x3b, 0x30, 0x0a, 0x14, 0x76, 0x37, 0x48, 0x2b, 0x93, 0xc9, 0xbf, 0x73, 0x28,
            0xf9, 0xb6, 0x41, 0x59,
        ];
        assert_eq!(
            super::settings(&envelope, 1024).unwrap(),
            [0x3f, 0, 0, 0, 8, 8, 8, 0, 0, 0, 0, 0x3e]
        );
    }
}
