//! # foundry-qr
//!
//! From-scratch QR Code encoder in pure, zero-dependency Rust that also compiles to WebAssembly.
//! GF(256) arithmetic, Reed-Solomon error correction, byte mode, versions 1–10, all 8 data masks
//! with penalty scoring, and BCH format/version information. Part of the Foundry Tools engines —
//! the same algorithm behind the in-browser QR tool, built from ISO/IEC 18004.
//!
//! ```
//! let qr = foundry_qr::generate("https://tools.rossward.dev", 'M').unwrap();
//! assert_eq!(qr.size, qr.version * 4 + 17);
//! ```

#![forbid(unsafe_code)]

/// A generated QR symbol.
pub struct Qr {
    pub version: usize,
    pub ec_level: char,
    pub mask: usize,
    pub size: usize,
    /// Row-major grid; `true` = dark module.
    pub modules: Vec<Vec<bool>>,
}

// ---------- GF(256), primitive 0x11d, generator 2 ----------
struct Gf { exp: [u8; 512], log: [u8; 256] }
impl Gf {
    fn new() -> Gf {
        let mut exp = [0u8; 512];
        let mut log = [0u8; 256];
        let mut x = 1u16;
        for i in 0..255 {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 { x ^= 0x11d; }
        }
        for i in 255..512 { exp[i] = exp[i - 255]; }
        Gf { exp, log }
    }
    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize] }
    }
}

fn rs_gen_poly(gf: &Gf, deg: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    for i in 0..deg {
        let mut next = vec![0u8; poly.len() + 1];
        for j in 0..poly.len() {
            next[j] ^= gf.mul(poly[j], gf.exp[i]);
            next[j + 1] ^= poly[j];
        }
        poly = next;
    }
    poly.reverse(); // big-endian: leading coeff first (matches rs_encode's expectation)
    poly
}

fn rs_encode(gf: &Gf, data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen = rs_gen_poly(gf, ec_len);
    let mut res = vec![0u8; ec_len];
    for &d in data {
        let factor = d ^ res[0];
        res.remove(0);
        res.push(0);
        if factor != 0 {
            for j in 0..ec_len { res[j] ^= gf.mul(gen[j + 1], factor); }
        }
    }
    res
}

// ---------- per-version tables (v1..v10) ----------
#[allow(dead_code)] // reference data used by the EC-totals test
const TOTAL_CW: [usize; 10] = [26, 44, 70, 100, 134, 172, 196, 242, 292, 346];
const REMAINDER: [usize; 10] = [0, 7, 7, 7, 7, 7, 0, 0, 0, 0];
const ALIGN: [&[usize]; 10] = [
    &[], &[6, 18], &[6, 22], &[6, 26], &[6, 30], &[6, 34],
    &[6, 22, 38], &[6, 24, 42], &[6, 26, 46], &[6, 28, 50],
];
// EC[version-1][level] = (ec_per_block, &[(blocks, data_per_block)]); level order L,M,Q,H
const EC: [[(usize, &[(usize, usize)]); 4]; 10] = [
    [(7, &[(1, 19)]), (10, &[(1, 16)]), (13, &[(1, 13)]), (17, &[(1, 9)])],
    [(10, &[(1, 34)]), (16, &[(1, 28)]), (22, &[(1, 22)]), (28, &[(1, 16)])],
    [(15, &[(1, 55)]), (26, &[(1, 44)]), (18, &[(2, 17)]), (22, &[(2, 13)])],
    [(20, &[(1, 80)]), (18, &[(2, 32)]), (26, &[(2, 24)]), (16, &[(4, 9)])],
    [(26, &[(1, 108)]), (24, &[(2, 43)]), (18, &[(2, 15), (2, 16)]), (22, &[(2, 11), (2, 12)])],
    [(18, &[(2, 68)]), (16, &[(4, 27)]), (24, &[(4, 19)]), (28, &[(4, 15)])],
    [(20, &[(2, 78)]), (18, &[(4, 31)]), (18, &[(2, 14), (4, 15)]), (26, &[(4, 13), (1, 14)])],
    [(24, &[(2, 97)]), (22, &[(2, 38), (2, 39)]), (22, &[(4, 18), (2, 19)]), (26, &[(4, 14), (2, 15)])],
    [(30, &[(2, 116)]), (22, &[(3, 36), (2, 37)]), (20, &[(4, 16), (4, 17)]), (24, &[(4, 12), (4, 13)])],
    [(18, &[(2, 68), (2, 69)]), (26, &[(4, 43), (1, 44)]), (24, &[(6, 19), (2, 20)]), (28, &[(6, 15), (2, 16)])],
];

fn level_index(lvl: char) -> Option<usize> { match lvl { 'L' => Some(0), 'M' => Some(1), 'Q' => Some(2), 'H' => Some(3), _ => None } }
fn level_bits(lvl: char) -> u32 { match lvl { 'L' => 0b01, 'M' => 0b00, 'Q' => 0b11, 'H' => 0b10, _ => 0 } }

fn data_codewords(v: usize, lvl: usize) -> usize {
    let (_, blocks) = EC[v - 1][lvl];
    blocks.iter().map(|(c, d)| c * d).sum()
}

fn encode_data(bytes: &[u8], version: usize, lvl: usize) -> Vec<u8> {
    let mut bits: Vec<u8> = Vec::new();
    let put = |bits: &mut Vec<u8>, val: u32, len: u32| { for i in (0..len).rev() { bits.push(((val >> i) & 1) as u8); } };
    let cc_bits = if version <= 9 { 8 } else { 16 };
    put(&mut bits, 0b0100, 4);
    put(&mut bits, bytes.len() as u32, cc_bits);
    for &b in bytes { put(&mut bits, b as u32, 8); }
    let cap = data_codewords(version, lvl) * 8;
    for _ in 0..4 { if bits.len() < cap { bits.push(0); } }
    while bits.len() % 8 != 0 { bits.push(0); }
    let pad = [0xECu8, 0x11];
    let mut pi = 0;
    while bits.len() < cap { put(&mut bits, pad[pi & 1] as u32, 8); pi += 1; }
    let mut cw = Vec::with_capacity(bits.len() / 8);
    for chunk in bits.chunks(8) {
        let mut v = 0u8;
        for &bit in chunk { v = (v << 1) | bit; }
        cw.push(v);
    }
    cw
}

fn build_codewords(gf: &Gf, text: &[u8], version: usize, lvl: usize) -> Vec<u8> {
    let data = encode_data(text, version, lvl);
    let (ec_len, spec) = EC[version - 1][lvl];
    struct Block { data: Vec<u8>, ec: Vec<u8> }
    let mut blocks: Vec<Block> = Vec::new();
    let mut p = 0;
    for &(cnt, dpb) in spec {
        for _ in 0..cnt {
            let d = data[p..p + dpb].to_vec();
            p += dpb;
            let ec = rs_encode(gf, &d, ec_len);
            blocks.push(Block { data: d, ec });
        }
    }
    let max_data = blocks.iter().map(|b| b.data.len()).max().unwrap();
    let mut out: Vec<u8> = Vec::new();
    for i in 0..max_data { for b in &blocks { if i < b.data.len() { out.push(b.data[i]); } } }
    for i in 0..ec_len { for b in &blocks { out.push(b.ec[i]); } }
    out
}

// ---------- BCH ----------
fn format_info(lvl: char, mask: usize) -> u32 {
    let data = (level_bits(lvl) << 3) | mask as u32;
    let mut rem = data << 10;
    for i in (10..=14).rev() { if (rem >> i) & 1 != 0 { rem ^= 0b10100110111 << (i - 10); } }
    ((data << 10) | rem) ^ 0b101010000010010
}
fn version_info(version: usize) -> u32 {
    let mut rem = (version as u32) << 12;
    for i in (12..=17).rev() { if (rem >> i) & 1 != 0 { rem ^= 0b1111100100101 << (i - 12); } }
    ((version as u32) << 12) | rem
}

// ---------- matrix ----------
fn size_of(v: usize) -> usize { v * 4 + 17 }

fn place_finder(m: &mut [Vec<i8>], r: i32, c: i32) {
    let n = m.len() as i32;
    for i in -1..=7 {
        for j in -1..=7 {
            let (rr, cc) = (r + i, c + j);
            if rr < 0 || cc < 0 || rr >= n || cc >= n { continue; }
            let in_ring = (i >= 0 && i <= 6 && (j == 0 || j == 6)) || (j >= 0 && j <= 6 && (i == 0 || i == 6));
            let in_core = (2..=4).contains(&i) && (2..=4).contains(&j);
            m[rr as usize][cc as usize] = if in_ring || in_core { 1 } else { 0 };
        }
    }
}

fn place_functional(m: &mut Vec<Vec<i8>>, v: usize) {
    let n = m.len();
    place_finder(m, 0, 0);
    place_finder(m, 0, n as i32 - 7);
    place_finder(m, n as i32 - 7, 0);
    for i in 8..n - 8 {
        if m[6][i] == -1 { m[6][i] = if i % 2 == 0 { 1 } else { 0 }; }
        if m[i][6] == -1 { m[i][6] = if i % 2 == 0 { 1 } else { 0 }; }
    }
    m[n - 8][8] = 1; // dark module
    let ac = ALIGN[v - 1];
    for &r in ac {
        for &c in ac {
            if (r <= 7 && c <= 7) || (r <= 7 && c >= n - 8) || (r >= n - 8 && c <= 7) { continue; }
            for i in -2i32..=2 {
                for j in -2i32..=2 {
                    let val = if i.abs().max(j.abs()) != 1 { 1 } else { 0 };
                    m[(r as i32 + i) as usize][(c as i32 + j) as usize] = val;
                }
            }
        }
    }
}

fn reserve_info(v: usize, n: usize) -> Vec<Vec<bool>> {
    let mut res = vec![vec![false; n]; n];
    for i in 0..=8 { if i != 6 { res[8][i] = true; res[i][8] = true; } }
    for i in 0..8 { res[8][n - 1 - i] = true; res[n - 1 - i][8] = true; }
    res[n - 8][8] = true;
    if v >= 7 {
        for i in 0..6 { for j in 0..3 { res[i][n - 11 + j] = true; res[n - 11 + j][i] = true; } }
    }
    res
}

fn place_data(m: &mut [Vec<i8>], codewords: &[u8], v: usize) {
    let n = m.len();
    let res = reserve_info(v, n);
    let mut bits: Vec<u8> = Vec::new();
    for &cw in codewords { for i in (0..8).rev() { bits.push((cw >> i) & 1); } }
    for _ in 0..REMAINDER[v - 1] { bits.push(0); }
    let mut bi = 0;
    let mut up = true;
    let mut col = n as i32 - 1;
    while col > 0 {
        if col == 6 { col = 5; }
        for k in 0..n {
            let row = if up { n - 1 - k } else { k };
            for c in 0..2 {
                let cc = (col - c) as usize;
                if m[row][cc] == -1 && !res[row][cc] {
                    m[row][cc] = if bi < bits.len() { bits[bi] as i8 } else { 0 };
                    bi += 1;
                }
            }
        }
        up = !up;
        col -= 2;
    }
}

fn mask_fn(p: usize, r: usize, c: usize) -> bool {
    match p {
        0 => (r + c) % 2 == 0,
        1 => r % 2 == 0,
        2 => c % 3 == 0,
        3 => (r + c) % 3 == 0,
        4 => (r / 2 + c / 3) % 2 == 0,
        5 => (r * c) % 2 + (r * c) % 3 == 0,
        6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
        _ => ((r + c) % 2 + (r * c) % 3) % 2 == 0,
    }
}

fn penalty(m: &[Vec<u8>]) -> i32 {
    let n = m.len();
    let mut p = 0i32;
    // rule 1: runs of 5+
    for r in 0..n {
        let mut run = 1;
        for c in 1..n {
            if m[r][c] == m[r][c - 1] { run += 1; if run == 5 { p += 3; } else if run > 5 { p += 1; } } else { run = 1; }
        }
    }
    for c in 0..n {
        let mut run = 1;
        for r in 1..n {
            if m[r][c] == m[r - 1][c] { run += 1; if run == 5 { p += 3; } else if run > 5 { p += 1; } } else { run = 1; }
        }
    }
    // rule 2: 2x2 blocks
    for r in 0..n - 1 { for c in 0..n - 1 { let v = m[r][c]; if v == m[r][c + 1] && v == m[r + 1][c] && v == m[r + 1][c + 1] { p += 3; } } }
    // rule 3: finder-like patterns
    let pat1 = [1u8, 0, 1, 1, 1, 0, 1, 0, 0, 0, 0];
    let pat2 = [0u8, 0, 0, 0, 1, 0, 1, 1, 1, 0, 1];
    let matches = |r: usize, c: usize, horiz: bool, pat: &[u8; 11]| -> bool {
        for k in 0..11 { let v = if horiz { m[r][c + k] } else { m[r + k][c] }; if v != pat[k] { return false; } }
        true
    };
    for r in 0..n { for c in 0..=n - 11 { if matches(r, c, true, &pat1) || matches(r, c, true, &pat2) { p += 40; } } }
    for c in 0..n { for r in 0..=n - 11 { if matches(r, c, false, &pat1) || matches(r, c, false, &pat2) { p += 40; } } }
    // rule 4: dark ratio
    let dark: i32 = m.iter().flatten().map(|&x| x as i32).sum();
    let ratio = dark as f64 / (n * n) as f64 * 100.0;
    p += ((ratio - 50.0).abs() / 5.0).floor() as i32 * 10;
    p
}

fn place_format(m: &mut [Vec<u8>], lvl: char, mask: usize) {
    let n = m.len();
    let fmt = format_info(lvl, mask);
    let bit = |i: u32| ((fmt >> i) & 1) as u8;
    for i in 0..=5u32 { m[8][i as usize] = bit(i); }
    m[8][7] = bit(6); m[8][8] = bit(7); m[7][8] = bit(8);
    for i in 9..=14u32 { m[(14 - i) as usize][8] = bit(i); }
    for i in 0..=7u32 { m[8][n - 1 - i as usize] = bit(i); }
    for i in 8..=14u32 { m[n - 15 + i as usize][8] = bit(i); }
    m[n - 8][8] = 1;
}
fn place_version(m: &mut [Vec<u8>], v: usize) {
    if v < 7 { return; }
    let n = m.len();
    let vi = version_info(v);
    for i in 0..18u32 {
        let b = ((vi >> i) & 1) as u8;
        let (r, c) = ((i / 3) as usize, (i % 3) as usize);
        m[r][n - 11 + c] = b;
        m[n - 11 + c][r] = b;
    }
}

/// Generate a QR symbol for `text` at error-correction level `'L'|'M'|'Q'|'H'`.
pub fn generate(text: &str, ec_level: char) -> Result<Qr, &'static str> {
    let lvl_i = level_index(ec_level).ok_or("ec_level must be L/M/Q/H")?;
    let gf = Gf::new();
    let bytes = text.as_bytes();
    let mut version = 0usize;
    for v in 1..=10 {
        let cc_bits = if v <= 9 { 8 } else { 16 };
        let need = 4 + cc_bits + bytes.len() * 8;
        if need <= data_codewords(v, lvl_i) * 8 { version = v; break; }
    }
    if version == 0 { return Err("text too long for versions 1-10 at this EC level"); }

    let codewords = build_codewords(&gf, bytes, version, lvl_i);
    let n = size_of(version);

    // base matrix with functional patterns + data placed (unmasked)
    let mut base = vec![vec![-1i8; n]; n];
    place_functional(&mut base, version);
    place_data(&mut base, &codewords, version);

    // functional-or-reserved map
    let mut func = vec![vec![false; n]; n];
    {
        let mut tmp = vec![vec![-1i8; n]; n];
        place_functional(&mut tmp, version);
        for r in 0..n { for c in 0..n { if tmp[r][c] != -1 { func[r][c] = true; } } }
        let res = reserve_info(version, n);
        for r in 0..n { for c in 0..n { if res[r][c] { func[r][c] = true; } } }
    }

    let mut best: Option<(i32, Vec<Vec<u8>>, usize)> = None;
    for mask in 0..8 {
        let mut m: Vec<Vec<u8>> = base.iter().map(|row| row.iter().map(|&v| if v == -1 { 0 } else { v as u8 }).collect()).collect();
        for r in 0..n { for c in 0..n { if !func[r][c] && mask_fn(mask, r, c) { m[r][c] ^= 1; } } }
        place_format(&mut m, ec_level, mask);
        place_version(&mut m, version);
        let score = penalty(&m);
        if best.as_ref().map_or(true, |b| score < b.0) { best = Some((score, m, mask)); }
    }
    let (_, m, mask) = best.unwrap();
    let modules = m.iter().map(|row| row.iter().map(|&v| v != 0).collect()).collect();
    Ok(Qr { version, ec_level, mask, size: n, modules })
}

/// WebAssembly bindings (only built for wasm32).
#[cfg(target_arch = "wasm32")]
mod wasm {
    use wasm_bindgen::prelude::*;

    /// Returns the QR as a flat row-major Vec<u8> of 0/1 (length = size*size).
    /// Read `size` separately via [`qr_size`].
    #[wasm_bindgen]
    pub fn qr_modules(text: &str, ec_level: char) -> Result<Vec<u8>, JsError> {
        let q = super::generate(text, ec_level).map_err(JsError::new)?;
        Ok(q.modules.into_iter().flatten().map(|b| b as u8).collect())
    }
    #[wasm_bindgen]
    pub fn qr_size(text: &str, ec_level: char) -> Result<usize, JsError> {
        Ok(super::generate(text, ec_level).map_err(JsError::new)?.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gf_exp_log_inverse() {
        let gf = Gf::new();
        for x in 1u8..=255 { assert_eq!(gf.exp[gf.log[x as usize] as usize], x); }
    }

    #[test]
    fn ec_block_totals_match_published() {
        for v in 1..=10 {
            for lvl in 0..4 {
                let (ec, blocks) = EC[v - 1][lvl];
                let total: usize = blocks.iter().map(|(c, d)| c * (d + ec)).sum();
                assert_eq!(total, TOTAL_CW[v - 1], "v{} lvl{}", v, lvl);
            }
        }
    }

    #[test]
    fn reed_solomon_zero_syndromes() {
        let gf = Gf::new();
        let data: Vec<u8> = (0..16).map(|i| (i * 7 + 3) as u8).collect();
        let ec_len = 10;
        let ec = rs_encode(&gf, &data, ec_len);
        let mut full = data.clone();
        full.extend_from_slice(&ec);
        // syndromes S_i = C(alpha^i) for i in 0..ec_len must all be zero
        for i in 0..ec_len {
            let mut s = 0u8;
            let mut xp = 0usize;
            for &coef in full.iter().rev() {
                s ^= gf.mul(coef, gf.exp[(xp * i) % 255]);
                xp += 1;
            }
            assert_eq!(s, 0, "syndrome {} nonzero", i);
        }
    }

    #[test]
    fn bch_format_and_version() {
        assert_eq!(format_info('M', 0), 0b101010000010010);
        assert_eq!(format_info('L', 0), 0b111011111000100);
        assert_eq!(format_info('Q', 0), 0b011010101011111);
        assert_eq!(format_info('H', 0), 0b001011010001001);
        assert_eq!(version_info(7), 0x07C94);
        assert_eq!(version_info(8), 0x085BC);
        assert_eq!(version_info(9), 0x09A99);
        assert_eq!(version_info(10), 0x0A4D3);
    }

    #[test]
    fn end_to_end_structure() {
        let q = generate("https://tools.rossward.dev", 'M').unwrap();
        assert_eq!(q.size, q.version * 4 + 17);
        // finder pattern top-left: ring dark + 3x3 core dark
        for i in 0..7 { assert!(q.modules[0][i] && q.modules[6][i] && q.modules[i][0] && q.modules[i][6]); }
        for i in 2..=4 { for j in 2..=4 { assert!(q.modules[i][j]); } }
        // dark module
        assert!(q.modules[q.size - 8][8]);
        // timing row alternates
        for i in 8..q.size - 8 { assert_eq!(q.modules[6][i], i % 2 == 0); }
    }
}
