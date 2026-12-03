use std::{env, fs, io, path::PathBuf};

const SEED_WORDS: usize = 18 + 4 * 256;
// One integer word, the fractional words used by Blowfish, and 64 guard bits.
type Fixed = [u32; 1 + SEED_WORDS + 2];

fn divide(words: &mut Fixed, divisor: u32) {
    let divisor = u64::from(divisor);
    let mut remainder = 0;
    for word in words {
        let dividend = (remainder << 32) | u64::from(*word);
        *word = (dividend / divisor) as u32;
        remainder = dividend % divisor;
    }
}

// Add sign * weight * atan(1/q) using its alternating odd-power series.
fn accumulate_atan(sum: &mut Fixed, weight: u32, q: u32, mut sign: i64) {
    let mut power = [0; 1 + SEED_WORDS + 2];
    power[0] = weight;
    divide(&mut power, q);
    for odd in (1..).step_by(2) {
        let mut term = power;
        divide(&mut term, odd);
        if term.iter().all(|&word| word == 0) {
            break;
        }
        let mut carry = 0;
        for (digit, addend) in sum.iter_mut().zip(&term).rev() {
            let total = i64::from(*digit) + sign * i64::from(*addend) + carry;
            *digit = total as u32;
            carry = total >> 32;
        }
        divide(&mut power, q * q);
        sign = -sign;
    }
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    // Machin's formula produces pi. Its fractional words initialize P, then S.
    let mut pi = [0; 1 + SEED_WORDS + 2];
    accumulate_atan(&mut pi, 16, 5, 1);
    accumulate_atan(&mut pi, 4, 239, -1);
    let bytes: Vec<_> = pi[1..=SEED_WORDS]
        .iter()
        .flat_map(|word| word.to_be_bytes())
        .collect();
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    fs::write(out.join("blowfish-seed.bin"), bytes)
}
