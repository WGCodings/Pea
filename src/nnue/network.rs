pub const HIDDEN_SIZE: usize = 1536;
pub const L2_SIZE: usize = 16;
pub const L3_SIZE: usize = 32;
pub const NUM_OUTPUT_BUCKETS: usize = 8;
pub const NUM_INPUT_BUCKETS: usize = 4;
const SCALE: f32 = 400.0;
const QA: i16 = 255;
const Q1: i32 = 64;
pub const FT_SHIFT: u32 = 9;
const L1_DEQUANT: f32 = 1.0 / ((QA as f32 * QA as f32 / (1u32 << FT_SHIFT) as f32) * Q1 as f32);
const HALF: usize = HIDDEN_SIZE / 2;
const L1_CHUNKS: usize = HIDDEN_SIZE / 4;

const KING_BUCKET_LAYOUT: [usize; 64] =  [
    0, 0, 1, 1,1,1,0,0,
    2, 2, 2, 2,2,2,2,2,
    3, 3, 3, 3,3,3,3,3,
    3, 3, 3, 3,3,3,3,3,
    3, 3, 3, 3,3,3,3,3,
    3, 3, 3, 3,3,3,3,3,
    3, 3, 3, 3,3,3,3,3,
    3, 3, 3, 3,3,3,3,3
];
use shakmaty::{Board, Chess, Color, Position, Role};

static NNUE: Network = unsafe { std::mem::transmute(*include_bytes!("../../nnue/files/quantised.bin")) };

// =====================================================================================================================//
// NNUE NETWORK IS TRAINED BY THE BULLET CRATE AND CODE HAS BEEN REUSED FROM ONE OF THE EXAMPLES TO DO THE INFERENCE
// =====================================================================================================================//


/// Returns the bucket
pub fn get_bucket(board: &Board, perspective: Color) -> (usize,bool) {
    let king_sq = board.king_of(perspective).unwrap();
    let mut sq_idx = king_sq.to_usize();
    if perspective == Color::Black {
        sq_idx ^= 56;
    }

    let is_mirrored = sq_idx % 8 > 3;

    (KING_BUCKET_LAYOUT[sq_idx],is_mirrored)
}

#[inline(always)]
pub fn calculate_index(mut side: usize, mut sq_idx: usize, piece_type: usize, perspective: Color, bucket: usize, is_mirrored : bool) -> usize {
    if perspective == Color::Black {
        side = 1 - side;
        sq_idx ^= 56;
    }

    if is_mirrored{
        sq_idx ^= 7;
    }

    bucket * 768 + side * 384 + piece_type * 64 + sq_idx
}

#[inline(always)]
pub fn role_index(role: Role) -> usize {
    match role {
        Role::Pawn => 0,
        Role::Knight => 1,
        Role::Bishop => 2,
        Role::Rook => 3,
        Role::Queen => 4,
        Role::King => 5,
    }
}

/// This is the quantised format that bullet outputs.
#[repr(C)]
pub struct Network {
    pub(crate) feature_weights: [Accumulator; 768 * NUM_INPUT_BUCKETS],
    pub(crate) feature_bias: Accumulator,
    l1_weights: [[i8; HIDDEN_SIZE * L2_SIZE]; NUM_OUTPUT_BUCKETS],
    l1_bias: [[f32; L2_SIZE]; NUM_OUTPUT_BUCKETS],
    l2_weights: [[[f32; L3_SIZE]; L2_SIZE]; NUM_OUTPUT_BUCKETS],
    l2_bias: [[f32; L3_SIZE]; NUM_OUTPUT_BUCKETS],
    l3_weights: [[f32; L3_SIZE]; NUM_OUTPUT_BUCKETS],
    l3_bias: [f32; NUM_OUTPUT_BUCKETS],
}

#[repr(C, align(64))]
struct FtOut([u8; HIDDEN_SIZE]);

// Shared implementations for avx2 and non avx2
impl Network {
    pub fn load() -> &'static Network {
        &NNUE
    }

    fn bucket(pos: &Chess) -> usize {
        let divisor = 32usize.div_ceil(NUM_OUTPUT_BUCKETS);
        (pos.board().occupied().count() - 2) / divisor
    }
    pub fn evaluate(&self, us: &Accumulator, them: &Accumulator, pos: &Chess) -> i32 {
        self.evaluate_bucket(us, them, Self::bucket(pos)) as i32
    }

    pub fn evaluate_bucket(&self, us: &Accumulator, them: &Accumulator, bucket: usize) -> f32 {

        // TODO is initialised everytime and then overwritten, can be more efficient
        let mut ft = FtOut([0; HIDDEN_SIZE]);
        activate_ft(&us.vals, &mut ft.0[..HALF]);
        activate_ft(&them.vals, &mut ft.0[HALF..]);

        let sums = l1_forward(&ft.0, &self.l1_weights[bucket]);
        let mut l1 = [0f32; L2_SIZE];
        for i in 0..L2_SIZE {
            l1[i] = (sums[i] as f32 * L1_DEQUANT + self.l1_bias[bucket][i]).max(0.0).min(1.0);
        }

        let mut l2 = self.l2_bias[bucket];
        for (i, &x) in l1.iter().enumerate() {
            let w = &self.l2_weights[bucket][i];
            for o in 0..L3_SIZE {
                l2[o] += x * w[o];
            }
        }
        for v in l2.iter_mut() {
            *v = v.max(0.0).min(1.0);
        }

        let w = &self.l3_weights[bucket];
        let mut partial = [0f32; 8];
        for (a, w) in l2.chunks_exact(8).zip(w.chunks_exact(8)) {
            for k in 0..8 {
                partial[k] += w[k] * a[k];
            }
        }
        let out = self.l3_bias[bucket] + partial.iter().sum::<f32>();

        let raw = out * SCALE;

        map_eval(raw)
    }
}

#[cfg(target_feature = "avx2")]
fn activate_ft(acc: &[i16; HIDDEN_SIZE], out: &mut [u8]) {
    use std::arch::x86_64::*;
    unsafe {
        let zero = _mm256_setzero_si256();
        let qa = _mm256_set1_epi16(QA);
        let a_ptr = acc.as_ptr();
        let b_ptr = acc.as_ptr().add(HALF);
        let o_ptr = out.as_mut_ptr();

        for i in (0..HALF).step_by(32) {
            let a0 = _mm256_min_epi16(_mm256_max_epi16(_mm256_load_si256(a_ptr.add(i).cast()), zero), qa);
            let a1 = _mm256_min_epi16(_mm256_max_epi16(_mm256_load_si256(a_ptr.add(i + 16).cast()), zero), qa);
            let b0 = _mm256_min_epi16(_mm256_load_si256(b_ptr.add(i).cast()), qa);
            let b1 = _mm256_min_epi16(_mm256_load_si256(b_ptr.add(i + 16).cast()), qa);

            let p0 = _mm256_mulhi_epi16(_mm256_slli_epi16::<7>(a0), b0);
            let p1 = _mm256_mulhi_epi16(_mm256_slli_epi16::<7>(a1), b1);

            let packed = _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packus_epi16(p0, p1));
            _mm256_storeu_si256(o_ptr.add(i).cast(), packed);
        }
    }
}

#[cfg(not(target_feature = "avx2"))]
fn activate_ft(acc: &[i16; HIDDEN_SIZE], out: &mut [u8]) {
    for i in 0..HALF {
        let a = i32::from(acc[i]).clamp(0, i32::from(QA));
        let b = i32::from(acc[i + HALF]).clamp(0, i32::from(QA));
        out[i] = ((a * b) >> FT_SHIFT) as u8;
    }
}

#[cfg(target_feature = "avx2")]
fn l1_forward(input: &[u8; HIDDEN_SIZE], weights: &[i8; HIDDEN_SIZE * L2_SIZE]) -> [i32; L2_SIZE] {
    use std::arch::x86_64::*;
    const _: () = assert!(L2_SIZE == 16, "the AVX2l is written for 16 outputs");

    unsafe {
        let mut nnz = [0u16; L1_CHUNKS + 8];
        let mut count = 0;
        let in_ptr = input.as_ptr();
        let zero = _mm256_setzero_si256();
        let mut base = _mm_setzero_si128();
        let step = _mm_set1_epi16(8);

        for c in (0..L1_CHUNKS).step_by(8) {
            let v = _mm256_load_si256(in_ptr.add(c * 4).cast());
            let is_zero = _mm256_cmpeq_epi32(v, zero);
            let mask = (!_mm256_movemask_ps(_mm256_castsi256_ps(is_zero)) & 0xFF) as usize;

            let offsets = _mm_load_si128(NNZ_TABLE.0[mask].as_ptr().cast());
            _mm_storeu_si128(nnz.as_mut_ptr().add(count).cast(), _mm_add_epi16(base, offsets));
            count += mask.count_ones() as usize;
            base = _mm_add_epi16(base, step);
        }

        let ones = _mm256_set1_epi16(1);
        let in32 = in_ptr.cast::<i32>();
        let w_ptr = weights.as_ptr();

        let mut acc0 = _mm256_setzero_si256();
        let mut acc1 = _mm256_setzero_si256();
        let mut acc2 = _mm256_setzero_si256();
        let mut acc3 = _mm256_setzero_si256();
        let mut j = 0;
        while j + 1 < count {
            let ca = nnz[j] as usize;
            let cb = nnz[j + 1] as usize;
            let xa = _mm256_set1_epi32(*in32.add(ca));
            let xb = _mm256_set1_epi32(*in32.add(cb));
            let wa0 = _mm256_load_si256(w_ptr.add(ca * 64).cast());
            let wa1 = _mm256_load_si256(w_ptr.add(ca * 64 + 32).cast());
            let wb0 = _mm256_load_si256(w_ptr.add(cb * 64).cast());
            let wb1 = _mm256_load_si256(w_ptr.add(cb * 64 + 32).cast());
            acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(_mm256_maddubs_epi16(xa, wa0), ones));
            acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(_mm256_maddubs_epi16(xa, wa1), ones));
            acc2 = _mm256_add_epi32(acc2, _mm256_madd_epi16(_mm256_maddubs_epi16(xb, wb0), ones));
            acc3 = _mm256_add_epi32(acc3, _mm256_madd_epi16(_mm256_maddubs_epi16(xb, wb1), ones));
            j += 2;
        }
        if j < count {
            let c = nnz[j] as usize;
            let x = _mm256_set1_epi32(*in32.add(c));
            let w0 = _mm256_load_si256(w_ptr.add(c * 64).cast());
            let w1 = _mm256_load_si256(w_ptr.add(c * 64 + 32).cast());
            acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(_mm256_maddubs_epi16(x, w0), ones));
            acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(_mm256_maddubs_epi16(x, w1), ones));
        }
        acc0 = _mm256_add_epi32(acc0, acc2);
        acc1 = _mm256_add_epi32(acc1, acc3);

        let mut out = [0i32; L2_SIZE];
        _mm256_storeu_si256(out.as_mut_ptr().cast(), acc0);
        _mm256_storeu_si256(out.as_mut_ptr().add(8).cast(), acc1);
        out
    }
}

#[cfg(not(target_feature = "avx2"))]
fn l1_forward(input: &[u8; HIDDEN_SIZE], weights: &[i8; HIDDEN_SIZE * L2_SIZE]) -> [i32; L2_SIZE] {
    let mut out = [0i32; L2_SIZE];
    for c in 0..L1_CHUNKS {
        let x = &input[c * 4..c * 4 + 4];
        if x == [0, 0, 0, 0] {
            continue;
        }
        for (o, sum) in out.iter_mut().enumerate() {
            let w = &weights[(c * L2_SIZE + o) * 4..(c * L2_SIZE + o) * 4 + 4];
            for k in 0..4 {
                *sum += i32::from(x[k]) * i32::from(w[k]);
            }
        }
    }
    out
}
/// A column of the feature-weights matrix.
/// Note the `align(64)`.
#[derive(Clone, Copy)]
#[repr(C, align(64))]
pub struct Accumulator {
    pub(crate) vals: [i16; HIDDEN_SIZE],
}

impl Accumulator {
    /// Initialised with bias so we can just efficiently
    /// operate on it afterwards.
    pub fn new(net: &Network) -> Self {
        net.feature_bias
    }
}

/// Copy source acc to dest acc and apply adds and removes
#[inline(always)]
pub fn update_into(dest_acc: *mut Accumulator, source_acc: *const Accumulator, adds: &[usize], removes: &[usize], net: &Network) {
    #[cfg(target_feature = "avx2")]
    unsafe {
        use std::arch::x86_64::*;
        const REGS: usize = 16;
        const TILE: usize = REGS * 16;

        let s = (*source_acc).vals.as_ptr();
        let d = (*dest_acc).vals.as_mut_ptr();
        let mut t = 0;
        while t < HIDDEN_SIZE {
            let mut r = [_mm256_setzero_si256(); REGS];
            for k in 0..REGS {
                r[k] = _mm256_load_si256(s.add(t + 16 * k).cast());
            }
            for &a in adds {
                let w = net.feature_weights[a].vals.as_ptr().add(t);
                for k in 0..REGS {
                    r[k] = _mm256_add_epi16(r[k], _mm256_load_si256(w.add(16 * k).cast()));
                }
            }
            for &rm in removes {
                let w = net.feature_weights[rm].vals.as_ptr().add(t);
                for k in 0..REGS {
                    r[k] = _mm256_sub_epi16(r[k], _mm256_load_si256(w.add(16 * k).cast()));
                }
            }
            for k in 0..REGS {
                _mm256_store_si256(d.add(t + 16 * k).cast(), r[k]);
            }
            t += TILE;
        }
    }
    #[cfg(not(target_feature = "avx2"))]
    unsafe {
        let source_vals = (*source_acc).vals;
        let dest_vals = &mut (*dest_acc).vals;
        *dest_vals = source_vals;
        for &a in adds {
            for (x, w) in dest_vals.iter_mut().zip(&net.feature_weights[a].vals) { *x = x.wrapping_add(*w); }
        }
        for &rm in removes {
            for (x, w) in dest_vals.iter_mut().zip(&net.feature_weights[rm].vals) { *x = x.wrapping_sub(*w); }
        }
    }
}

// L1: u8 inputs x i8 weights, skipping 4-byte chunks that are all zero
// Ty to Viridithas for all the simd ideas
#[cfg(target_feature = "avx2")]
#[repr(C, align(16))]
struct NnzTable([[u16; 8]; 256]);
#[cfg(target_feature = "avx2")]
static NNZ_TABLE: NnzTable = {
    let mut table = [[0u16; 8]; 256];
    let mut mask = 0;
    while mask < 256 {
        let mut bits = mask;
        let mut n = 0;
        while bits != 0 {
            table[mask][n] = bits.trailing_zeros() as u16;
            bits &= bits - 1;
            n += 1;
        }
        mask += 1;
    }
    NnzTable(table)
};

use std::sync::LazyLock;

const T_B: f64 = 1.0;
const T_C: f64 = 350.0;
const T_K: f64 = 150.0;
const T_SCALE: f64 = 400.0;
const MAP_RANGE: usize = 4096; // table covers raw = out*400 in [-4096, 4096]

fn det_exp(x: f64) -> f64 {
    if x > 700.0 { return f64::INFINITY; }
    if x < -700.0 { return 0.0; }
    const LN2: f64 = 0.693_147_180_559_945_3;
    // x = n*ln2 + r, |r| <= ln2/2
    let n = (x / LN2 + if x >= 0.0 { 0.5 } else { -0.5 }) as i64;
    let r = x - n as f64 * LN2;
    // e^r by Taylor series (|r| < 0.35: 16 terms is far below f64 precision)
    let mut term = 1.0;
    let mut sum = 1.0;
    for i in 1..=16 {
        term = term * r / i as f64;
        sum += term;
    }
    // multiply by 2^n, built exactly from its bits
    sum * f64::from_bits(((n + 1023) as u64) << 52)
}

fn sig(x: f64) -> f64 { 1.0 / (1.0 + det_exp(-x)) }
fn target(x: f64) -> f64 {
    (1.0 - T_B) * sig(x / T_SCALE) + T_B / 2.0 * (sig((x - T_C) / T_K) + sig((x + T_C) / T_K))
}

static EVAL_MAP: LazyLock<Vec<f32>> = LazyLock::new(|| {
    let mut t = vec![0.0f32; 2 * MAP_RANGE + 1];
    for j in 1..=MAP_RANGE {
        let y = sig(j as f64 / 400.0);
        let (mut lo, mut hi) = (0.0, 20000.0);
        for _ in 0..60 {
            let m = 0.5 * (lo + hi);
            if target(m) < y { lo = m } else { hi = m }
        }
        let v = (0.5 * (lo + hi)) as f32;
        t[MAP_RANGE + j] = v;
        t[MAP_RANGE - j] = -v;
    }
    t
});

#[inline]
pub fn map_eval(raw: f32) -> f32 {
    let t = &*EVAL_MAP;
    let n = 2 * MAP_RANGE;
    let pos = raw + MAP_RANGE as f32;
    if pos <= 0.0 {
        return t[0] + pos * (t[1] - t[0]);
    }
    if pos >= n as f32 {
        return t[n] + (pos - n as f32) * (t[n] - t[n - 1]);
    }
    let i = pos as usize;
    let frac = pos - i as f32;
    t[i] + frac * (t[i + 1] - t[i])
}