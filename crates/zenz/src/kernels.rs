//! Small-batch matmul / dot kernels tuned for IME-sized inputs (a handful of
//! rows): the weight matrix is streamed exactly once, never packed, and
//! column blocks are spread over a small dedicated thread pool.

use std::sync::{Arc, OnceLock};

pub(crate) fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, 6);
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .thread_name(|i| format!("sweet-zenz-{i}"))
            .build()
            .expect("thread pool")
    })
}

#[derive(Clone, Copy)]
struct SendPtr(*mut f32);
unsafe impl Send for SendPtr {}
unsafe impl Sync for SendPtr {}

/// Activations share one int8 scale per row and group of this many k.
/// Smaller groups follow the outlier features of GPT-2 activations more closely.
pub const GROUP: usize = 32;

/// Per-column symmetric INT8 quantized weight matrix `[k, n]`, pre-packed into
/// contiguous 16-column strips. Within a strip, each run of 4 consecutive k
/// is stored per column (`[n_blocks, k_pad / 4, 16, 4]`), the order in which
/// integer dot product instructions (`SDOT`, `vpmaddubsw`) consume it. `k` is
/// zero-padded to a multiple of [`GROUP`].
pub struct Q8Matrix {
    k: usize,
    n: usize,
    n_blocks: usize,
    k_pad: usize,
    data: Q8Data,
}

/// Pre-packed int8 weights of length `n_blocks * k_pad * 16` and per-column
/// dequantization scales of length `n_blocks * 16`.
enum Q8Data {
    Owned { q: Vec<i8>, scales: Vec<f32> },
    /// Byte offsets into a mapped cache file, which every process and every
    /// loaded copy of the library can share.
    Mapped { map: Arc<memmap2::Mmap>, q: usize, scales: usize },
}

fn padded_k(k: usize) -> usize {
    k.div_ceil(GROUP) * GROUP
}

/// Index of weight `(kk, c)` within a packed strip.
fn packed_index(kk: usize, c: usize) -> usize {
    kk / 4 * 64 + c * 4 + kk % 4
}

impl Q8Matrix {
    pub fn k(&self) -> usize {
        self.k
    }

    pub fn n(&self) -> usize {
        self.n
    }

    pub fn q_len(&self) -> usize {
        self.n_blocks * self.k_pad * 16
    }

    pub fn scales_len(&self) -> usize {
        self.n_blocks * 16
    }

    pub fn q(&self) -> &[i8] {
        match &self.data {
            Q8Data::Owned { q, .. } => q,
            Q8Data::Mapped { map, q, .. } => {
                let bytes = &map[*q..*q + self.q_len()];
                // SAFETY: i8 has the size and alignment of u8.
                unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const i8, bytes.len()) }
            }
        }
    }

    pub fn scales(&self) -> &[f32] {
        match &self.data {
            Q8Data::Owned { scales, .. } => scales,
            Q8Data::Mapped { map, scales, .. } => {
                let bytes = &map[*scales..*scales + self.scales_len() * 4];
                // SAFETY: `mapped` checked that the offset keeps f32 alignment
                // within the page-aligned mapping.
                unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const f32, self.scales_len()) }
            }
        }
    }

    /// The quantized weight at `(kk, j)`, without its column scale.
    pub fn weight(&self, kk: usize, j: usize) -> i8 {
        assert!(kk < self.k && j < self.n);
        self.q()[j / 16 * self.k_pad * 16 + packed_index(kk, j % 16)]
    }

    /// A matrix stored in `map` at the given byte offsets, or `None` if it
    /// does not fit.
    pub fn mapped(map: &Arc<memmap2::Mmap>, k: usize, n: usize, q: usize, scales: usize) -> Option<Self> {
        let n_blocks = n.div_ceil(16);
        let k_pad = padded_k(k);
        let q_len = n_blocks.checked_mul(k_pad)?.checked_mul(16)?;
        let s_len = n_blocks.checked_mul(16 * 4)?;
        let fits = |off: usize, len: usize| off.checked_add(len).is_some_and(|end| end <= map.len());
        (fits(q, q_len)
            && fits(scales, s_len)
            && (map.as_ptr() as usize + scales).is_multiple_of(std::mem::align_of::<f32>()))
        .then(|| Self {
            k,
            n,
            n_blocks,
            k_pad,
            data: Q8Data::Mapped { map: Arc::clone(map), q, scales },
        })
    }

    pub fn from_f32(w: &[f32], k: usize, n: usize) -> Self {
        assert!(w.len() >= k * n);
        let n_blocks = n.div_ceil(16);
        let n_pad = n_blocks * 16;
        let k_pad = padded_k(k);
        let mut scales = vec![0f32; n_pad];
        let mut q = vec![0i8; n_blocks * k_pad * 16];

        let quantize_block = |jb: usize, q_strip: &mut [i8], sc_strip: &mut [f32]| {
            let j_base = jb * 16;
            let cols = (n - j_base).min(16);
            let mut max_abs = [0f32; 16];
            for kk in 0..k {
                let row = &w[kk * n + j_base..kk * n + j_base + cols];
                for c in 0..cols {
                    let a = row[c].abs();
                    if a > max_abs[c] {
                        max_abs[c] = a;
                    }
                }
            }
            let mut inv = [0f32; 16];
            for c in 0..cols {
                if max_abs[c] > 0.0 {
                    sc_strip[c] = max_abs[c] / 127.0;
                    inv[c] = 127.0 / max_abs[c];
                }
            }
            for kk in 0..k {
                let row = &w[kk * n + j_base..kk * n + j_base + cols];
                for c in 0..cols {
                    q_strip[packed_index(kk, c)] =
                        (row[c] * inv[c]).round().clamp(-127.0, 127.0) as i8;
                }
            }
        };

        if n_blocks >= 8 && k * n >= 65_536 {
            use rayon::prelude::*;
            pool().install(|| {
                q.par_chunks_exact_mut(k_pad * 16)
                    .zip(scales.par_chunks_exact_mut(16))
                    .enumerate()
                    .for_each(|(jb, (q_strip, sc_strip))| quantize_block(jb, q_strip, sc_strip));
            });
        } else {
            for jb in 0..n_blocks {
                let q_strip = &mut q[jb * k_pad * 16..(jb + 1) * k_pad * 16];
                let sc_strip = &mut scales[jb * 16..(jb + 1) * 16];
                quantize_block(jb, q_strip, sc_strip);
            }
        }

        Self {
            k,
            n,
            n_blocks,
            k_pad,
            data: Q8Data::Owned { q, scales },
        }
    }
}

/// Activation rows quantized to int8 with one scale per row and [`GROUP`]:
/// `q` is `[m, k_pad]` (zero-padded) and `scales` is `[m, k_pad / GROUP]`.
#[derive(Default)]
pub struct QuantizedRows {
    q: Vec<i8>,
    scales: Vec<f32>,
    k_pad: usize,
    groups: usize,
}

impl QuantizedRows {
    pub fn quantize(&mut self, x: &[f32], m: usize, k: usize) {
        assert!(m.checked_mul(k).is_some_and(|len| x.len() >= len));
        let k_pad = padded_k(k);
        let groups = k_pad / GROUP;
        let (Some(q_len), Some(s_len)) = (m.checked_mul(k_pad), m.checked_mul(groups)) else {
            panic!("activation buffer is too large");
        };
        self.k_pad = k_pad;
        self.groups = groups;
        self.q.clear();
        self.q.resize(q_len, 0);
        self.scales.clear();
        self.scales.resize(s_len, 0.0);
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 is available.
            unsafe { quantize_rows_avx2(x, m, k, k_pad, &mut self.q, &mut self.scales) };
            return;
        }
        quantize_rows(x, m, k, k_pad, &mut self.q, &mut self.scales);
    }

    /// Quantized row `i` and its group scales.
    pub fn row(&self, i: usize) -> (&[i8], &[f32]) {
        (
            &self.q[i * self.k_pad..(i + 1) * self.k_pad],
            &self.scales[i * self.groups..(i + 1) * self.groups],
        )
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn quantize_rows_avx2(
    x: &[f32],
    m: usize,
    k: usize,
    k_pad: usize,
    q: &mut [i8],
    scales: &mut [f32],
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let groups = k_pad / GROUP;
    let abs_mask = _mm256_castsi256_ps(_mm256_set1_epi32(0x7fff_ffff));
    let pos_127 = _mm256_set1_ps(127.0);
    let neg_127 = _mm256_set1_ps(-127.0);
    for i in 0..m {
        for g in 0..groups {
            let lo = g * GROUP;
            if lo >= k {
                break;
            }
            let hi = (lo + GROUP).min(k);
            if hi - lo == GROUP {
                unsafe {
                    let sp = x.as_ptr().add(i * k + lo);
                    let v0 = _mm256_loadu_ps(sp);
                    let v1 = _mm256_loadu_ps(sp.add(8));
                    let v2 = _mm256_loadu_ps(sp.add(16));
                    let v3 = _mm256_loadu_ps(sp.add(24));
                    let m01 = _mm256_max_ps(
                        _mm256_and_ps(v0, abs_mask),
                        _mm256_and_ps(v1, abs_mask),
                    );
                    let m23 = _mm256_max_ps(
                        _mm256_and_ps(v2, abs_mask),
                        _mm256_and_ps(v3, abs_mask),
                    );
                    let mv = _mm256_max_ps(m01, m23);
                    let hi128 = _mm256_extractf128_ps(mv, 1);
                    let lo128 = _mm256_castps256_ps128(mv);
                    let m128 = _mm_max_ps(lo128, hi128);
                    let m64 = _mm_max_ps(m128, _mm_movehl_ps(m128, m128));
                    let m32 = _mm_max_ss(m64, _mm_shuffle_ps(m64, m64, 1));
                    let max_abs = _mm_cvtss_f32(m32);
                    if !(max_abs > 0.0 && max_abs.is_finite()) {
                        continue;
                    }
                    scales[i * groups + g] = max_abs / 127.0;
                    let vinv = _mm256_set1_ps(127.0 / max_abs);
                    let cvt = |v: __m256| {
                        let s = _mm256_mul_ps(v, vinv);
                        _mm256_cvtps_epi32(_mm256_max_ps(_mm256_min_ps(s, pos_127), neg_127))
                    };
                    let i0 = cvt(v0);
                    let i1 = cvt(v1);
                    let i2 = cvt(v2);
                    let i3 = cvt(v3);
                    let s01 = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(i0, i1));
                    let s23 = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(i2, i3));
                    let b0123 = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi16(s01, s23));
                    _mm256_storeu_si256(q.as_mut_ptr().add(i * k_pad + lo) as *mut __m256i, b0123);
                }
                continue;
            }
            let src = &x[i * k + lo..i * k + hi];
            let mut max_abs = 0f32;
            for &v in src {
                max_abs = max_abs.max(v.abs());
            }
            if !(max_abs > 0.0 && max_abs.is_finite()) {
                continue;
            }
            scales[i * groups + g] = max_abs / 127.0;
            let inv = 127.0 / max_abs;
            let dst = &mut q[i * k_pad + lo..i * k_pad + hi];
            for (d, &v) in dst.iter_mut().zip(src) {
                *d = (v * inv).round_ties_even().clamp(-127.0, 127.0) as i8;
            }
        }
    }
}

/// Written so that the compiler vectorizes it for the enabled features.
#[inline(always)]
fn quantize_rows(x: &[f32], m: usize, k: usize, k_pad: usize, q: &mut [i8], scales: &mut [f32]) {
    let groups = k_pad / GROUP;
    for i in 0..m {
        for g in 0..groups {
            let lo = g * GROUP;
            if lo >= k {
                break;
            }
            let hi = (lo + GROUP).min(k);
            let src = &x[i * k + lo..i * k + hi];
            let mut lanes = [0f32; 8];
            let (chunks, rest) = src.as_chunks::<8>();
            for chunk in chunks {
                for l in 0..8 {
                    lanes[l] = lanes[l].max(chunk[l].abs());
                }
            }
            let mut max_abs = lanes.iter().fold(0f32, |a, &b| a.max(b));
            for v in rest {
                max_abs = max_abs.max(v.abs());
            }
            if !(max_abs > 0.0 && max_abs.is_finite()) {
                continue;
            }
            scales[i * groups + g] = max_abs / 127.0;
            let inv = 127.0 / max_abs;
            let dst = &mut q[i * k_pad + lo..i * k_pad + hi];
            for (d, &v) in dst.iter_mut().zip(src) {
                *d = (v * inv).round_ties_even().clamp(-127.0, 127.0) as i8;
            }
        }
    }
}

thread_local! {
    /// Quantized activations of the current product. Taken out for the
    /// duration of a call, because a worker waiting for its tasks can run a
    /// nested inference on the same thread.
    static ACTIVATIONS: std::cell::Cell<QuantizedRows> = std::cell::Cell::new(QuantizedRows::default());
}

/// `y[m,n] (+)= x[m,k] @ w_q8[k,n] (+ bias[n])`, with `x` quantized to int8
/// per row and [`GROUP`] and accumulated in integers.
pub fn matmul_q8_bias(
    x: &[f32],
    w: &Q8Matrix,
    bias: Option<&[f32]>,
    y: &mut [f32],
    m: usize,
    accumulate: bool,
) {
    let (k, n, n_blocks) = (w.k, w.n, w.n_blocks);
    assert!(m.checked_mul(k).is_some_and(|len| x.len() >= len));
    assert!(m.checked_mul(n).is_some_and(|len| y.len() >= len));
    if let Some(b) = bias {
        assert!(b.len() >= n);
    }
    let mut act = ACTIVATIONS.take();
    act.quantize(x, m, k);
    let work = m.saturating_mul(k).saturating_mul(n);
    let threads = if work < 1 << 18 {
        1
    } else {
        // Small single-token projections do not have enough work for all workers.
        pool()
            .current_num_threads()
            .min((n_blocks / 2).max(1))
            .min(work.div_ceil(1 << 17))
    };
    let yp = SendPtr(y.as_mut_ptr());
    let act_ref = &act;
    let run = |b0: usize, b1: usize| {
        let yp = yp;
        // SAFETY: each task writes a disjoint column range [b0*16, min(b1*16, n)) of y.
        unsafe { matmul_q8_blocks(act_ref, w, bias, yp.0, m, b0, b1, accumulate) };
    };
    if threads == 1 {
        run(0, n_blocks);
    } else {
        // Dynamic lock-free strip claiming: faster cores naturally take more
        // strips while spawning only `threads - 1` scope tasks instead of `4 * threads`.
        let step = (n_blocks / (threads * 4)).clamp(1, 8);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let worker = || {
            loop {
                let b0 = next.fetch_add(step, std::sync::atomic::Ordering::Relaxed);
                if b0 >= n_blocks {
                    break;
                }
                run(b0, (b0 + step).min(n_blocks));
            }
        };
        pool().scope(|s| {
            for _ in 1..threads {
                s.spawn(|_| worker());
            }
            worker();
        });
    }
    ACTIVATIONS.set(act);
}

/// Which integer kernel [`matmul_q8_bias`] uses on this CPU.
pub fn q8_kernel() -> &'static str {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        return "avx2";
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            return "neon-dotprod";
        }
        return "neon";
    }
    #[allow(unreachable_code)]
    "generic"
}

#[allow(clippy::too_many_arguments)]
unsafe fn matmul_q8_blocks(
    a: &QuantizedRows,
    w: &Q8Matrix,
    bias: Option<&[f32]>,
    y: *mut f32,
    m: usize,
    b0: usize,
    b1: usize,
    accumulate: bool,
) {
    let bp = bias.map_or(std::ptr::null(), |b| b.as_ptr());
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        unsafe { matmul_q8_avx2(a, w, bp, y, m, b0, b1, accumulate) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            unsafe { matmul_q8_dotprod(a, w, bp, y, m, b0, b1, accumulate) };
        } else {
            unsafe { matmul_q8_neon(a, w, bp, y, m, b0, b1, accumulate) };
        }
        return;
    }
    #[allow(unreachable_code)]
    unsafe {
        matmul_q8_generic(a, w, bp, y, m, b0, b1, accumulate);
    }
}

/// Scales one tile of `R x 16` float accumulators by the column scales, adds
/// the bias, and stores (or accumulates) the columns that exist into `y`.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
unsafe fn store_tile(
    tile: &[[f32; 16]],
    scales: *const f32,
    bp: *const f32,
    y: *mut f32,
    i: usize,
    j: usize,
    n: usize,
    accumulate: bool,
) {
    let cols = (n - j).min(16);
    for (r, row) in tile.iter().enumerate() {
        unsafe {
            let yp = y.add((i + r) * n + j);
            for c in 0..cols {
                let b = if bp.is_null() { 0.0 } else { *bp.add(j + c) };
                let v = row[c] * *scales.add(j + c) + b;
                if accumulate {
                    *yp.add(c) += v;
                } else {
                    *yp.add(c) = v;
                }
            }
        }
    }
}

/// Portable fallback with the same integer arithmetic as the SIMD kernels.
#[allow(clippy::too_many_arguments)]
unsafe fn matmul_q8_generic(
    a: &QuantizedRows,
    w: &Q8Matrix,
    bp: *const f32,
    y: *mut f32,
    m: usize,
    b0: usize,
    b1: usize,
    accumulate: bool,
) {
    let k_pad = w.k_pad;
    let q = w.q();
    let scales = w.scales().as_ptr();
    for jb in b0..b1 {
        let strip = &q[jb * k_pad * 16..(jb + 1) * k_pad * 16];
        for i in 0..m {
            let (xq, xs) = a.row(i);
            let mut tile = [[0f32; 16]; 1];
            for (g, &sx) in xs.iter().enumerate() {
                let mut acc = [0i32; 16];
                for kk4 in g * GROUP / 4..(g + 1) * GROUP / 4 {
                    let xb = &xq[kk4 * 4..kk4 * 4 + 4];
                    let wb = &strip[kk4 * 64..kk4 * 64 + 64];
                    for c in 0..16 {
                        for t in 0..4 {
                            acc[c] += i32::from(xb[t]) * i32::from(wb[c * 4 + t]);
                        }
                    }
                }
                for c in 0..16 {
                    tile[0][c] += acc[c] as f32 * sx;
                }
            }
            unsafe { store_tile(&tile, scales, bp, y, i, jb * 16, w.n, accumulate) };
        }
    }
}

/// Rows per tile of the AVX2 kernel: 32-bit x86 has only 8 vector registers.
#[cfg(target_arch = "x86_64")]
const AVX2_ROWS: usize = 4;
#[cfg(target_arch = "x86")]
const AVX2_ROWS: usize = 2;

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn matmul_q8_avx2(
    a: &QuantizedRows,
    w: &Q8Matrix,
    bp: *const f32,
    y: *mut f32,
    m: usize,
    b0: usize,
    b1: usize,
    accumulate: bool,
) {
    let qp = w.q().as_ptr();
    let sp = w.scales().as_ptr();
    for jb in b0..b1 {
        let strip = unsafe { qp.add(jb * w.k_pad * 16) };
        let j = jb * 16;
        let mut i = 0;
        while i < m {
            let rows = (m - i).min(AVX2_ROWS);
            unsafe {
                match rows {
                    1 => micro_q8_avx2::<1>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                    2 => micro_q8_avx2::<2>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                    #[cfg(target_arch = "x86_64")]
                    3 => micro_q8_avx2::<3>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                    #[cfg(target_arch = "x86_64")]
                    _ => micro_q8_avx2::<4>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                    #[cfg(target_arch = "x86")]
                    _ => unreachable!(),
                }
            }
            i += rows;
        }
    }
}

/// `R` rows x 16 columns. `vpmaddubsw` multiplies unsigned by signed bytes,
/// so each activation's sign moves onto the weights (`vpsignb`). With both
/// in [-127, 127], a pair of products never saturates the 16-bit sums.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn micro_q8_avx2<const R: usize>(
    a: &QuantizedRows,
    strip: *const i8,
    scales: *const f32,
    bp: *const f32,
    y: *mut f32,
    i: usize,
    j: usize,
    n: usize,
    accumulate: bool,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    #[repr(align(32))]
    struct AlignedTile<const N: usize>([[f32; 16]; N]);
    unsafe {
        let ones = _mm256_set1_epi16(1);
        // Keep float accumulators in L1-aligned stack across groups so the hot
        // `kk4` inner loop uses <= 15 YMM registers with zero stack spills even
        // at R = 4 on x86_64.
        let mut tile = AlignedTile([[0f32; 16]; R]);
        let xq = a.q.as_ptr().add(i * a.k_pad);
        let xs = a.scales.as_ptr().add(i * a.groups);
        for g in 0..a.groups {
            let mut iacc = [[_mm256_setzero_si256(); 2]; R];
            for kk4 in g * GROUP / 4..(g + 1) * GROUP / 4 {
                let wp = strip.add(kk4 * 64);
                let w0 = _mm256_loadu_si256(wp as *const __m256i);
                let w1 = _mm256_loadu_si256(wp.add(32) as *const __m256i);
                for r in 0..R {
                    let x4 = (xq.add(r * a.k_pad + kk4 * 4) as *const i32).read_unaligned();
                    let xv = _mm256_set1_epi32(x4);
                    let xa = _mm256_abs_epi8(xv);
                    let p0 = _mm256_maddubs_epi16(xa, _mm256_sign_epi8(w0, xv));
                    let p1 = _mm256_maddubs_epi16(xa, _mm256_sign_epi8(w1, xv));
                    iacc[r][0] = _mm256_add_epi32(iacc[r][0], _mm256_madd_epi16(p0, ones));
                    iacc[r][1] = _mm256_add_epi32(iacc[r][1], _mm256_madd_epi16(p1, ones));
                }
            }
            for r in 0..R {
                let sx = _mm256_set1_ps(*xs.add(r * a.groups + g));
                let tp = tile.0[r].as_mut_ptr();
                let f0 = _mm256_fmadd_ps(_mm256_cvtepi32_ps(iacc[r][0]), sx, _mm256_load_ps(tp));
                let f1 = _mm256_fmadd_ps(
                    _mm256_cvtepi32_ps(iacc[r][1]),
                    sx,
                    _mm256_load_ps(tp.add(8)),
                );
                _mm256_store_ps(tp, f0);
                _mm256_store_ps(tp.add(8), f1);
            }
        }
        if j + 16 <= n {
            let sc0 = _mm256_loadu_ps(scales.add(j));
            let sc1 = _mm256_loadu_ps(scales.add(j + 8));
            let (b0, b1) = if bp.is_null() {
                (_mm256_setzero_ps(), _mm256_setzero_ps())
            } else {
                (_mm256_loadu_ps(bp.add(j)), _mm256_loadu_ps(bp.add(j + 8)))
            };
            for r in 0..R {
                let tp = tile.0[r].as_ptr();
                let mut v0 = _mm256_fmadd_ps(_mm256_load_ps(tp), sc0, b0);
                let mut v1 = _mm256_fmadd_ps(_mm256_load_ps(tp.add(8)), sc1, b1);
                let yp = y.add((i + r) * n + j);
                if accumulate {
                    v0 = _mm256_add_ps(_mm256_loadu_ps(yp), v0);
                    v1 = _mm256_add_ps(_mm256_loadu_ps(yp.add(8)), v1);
                }
                _mm256_storeu_ps(yp, v0);
                _mm256_storeu_ps(yp.add(8), v1);
            }
        } else {
            store_tile(&tile.0, scales, bp, y, i, j, n, accumulate);
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn matmul_q8_dotprod(
    a: &QuantizedRows,
    w: &Q8Matrix,
    bp: *const f32,
    y: *mut f32,
    m: usize,
    b0: usize,
    b1: usize,
    accumulate: bool,
) {
    let qp = w.q().as_ptr();
    let sp = w.scales().as_ptr();
    for jb in b0..b1 {
        let strip = unsafe { qp.add(jb * w.k_pad * 16) };
        let j = jb * 16;
        let mut i = 0;
        while i < m {
            let rows = (m - i).min(3);
            unsafe {
                match rows {
                    1 => micro_q8_dotprod::<1>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                    2 => micro_q8_dotprod::<2>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                    _ => micro_q8_dotprod::<3>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                }
            }
            i += rows;
        }
    }
}

/// `R` rows x 16 columns with `SDOT`: each instruction adds four 4-byte dot
/// products (4 columns x 4 k) to 32-bit lanes.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "dotprod")]
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn micro_q8_dotprod<const R: usize>(
    a: &QuantizedRows,
    strip: *const i8,
    scales: *const f32,
    bp: *const f32,
    y: *mut f32,
    i: usize,
    j: usize,
    n: usize,
    accumulate: bool,
) {
    use std::arch::aarch64::*;
    unsafe {
        let mut facc = [[vdupq_n_f32(0.0); 4]; R];
        let xq = a.q.as_ptr().add(i * a.k_pad);
        let xs = a.scales.as_ptr().add(i * a.groups);
        for g in 0..a.groups {
            let mut iacc = [[vdupq_n_s32(0); 4]; R];
            for kk4 in g * GROUP / 4..(g + 1) * GROUP / 4 {
                let wp = strip.add(kk4 * 64);
                let wv = [
                    vld1q_s8(wp),
                    vld1q_s8(wp.add(16)),
                    vld1q_s8(wp.add(32)),
                    vld1q_s8(wp.add(48)),
                ];
                for r in 0..R {
                    let x4 = (xq.add(r * a.k_pad + kk4 * 4) as *const i32).read_unaligned();
                    let xv = vreinterpretq_s8_s32(vdupq_n_s32(x4));
                    for c in 0..4 {
                        iacc[r][c] = vdotq_s32(iacc[r][c], wv[c], xv);
                    }
                }
            }
            for r in 0..R {
                let sx = vdupq_n_f32(*xs.add(r * a.groups + g));
                for c in 0..4 {
                    facc[r][c] = vfmaq_f32(facc[r][c], vcvtq_f32_s32(iacc[r][c]), sx);
                }
            }
        }
        let mut tile = [[0f32; 16]; R];
        for r in 0..R {
            for c in 0..4 {
                vst1q_f32(tile[r].as_mut_ptr().add(c * 4), facc[r][c]);
            }
        }
        store_tile(&tile, scales, bp, y, i, j, n, accumulate);
    }
}

/// For aarch64 CPUs without `SDOT` (Cortex-A53, A73 and older phones).
#[cfg(target_arch = "aarch64")]
#[allow(clippy::too_many_arguments)]
unsafe fn matmul_q8_neon(
    a: &QuantizedRows,
    w: &Q8Matrix,
    bp: *const f32,
    y: *mut f32,
    m: usize,
    b0: usize,
    b1: usize,
    accumulate: bool,
) {
    let qp = w.q().as_ptr();
    let sp = w.scales().as_ptr();
    for jb in b0..b1 {
        let strip = unsafe { qp.add(jb * w.k_pad * 16) };
        let j = jb * 16;
        let mut i = 0;
        while i < m {
            let rows = (m - i).min(2);
            unsafe {
                match rows {
                    1 => micro_q8_neon::<1>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                    _ => micro_q8_neon::<2>(a, strip, sp, bp, y, i, j, w.n, accumulate),
                }
            }
            i += rows;
        }
    }
}

/// `R` rows x 16 columns with widening multiplies: `SMULL` gives 16-bit
/// products of two columns x 4 k, and `SADALP` adds adjacent pairs to 32-bit
/// lanes. A final pairwise add leaves one lane per column.
#[cfg(target_arch = "aarch64")]
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn micro_q8_neon<const R: usize>(
    a: &QuantizedRows,
    strip: *const i8,
    scales: *const f32,
    bp: *const f32,
    y: *mut f32,
    i: usize,
    j: usize,
    n: usize,
    accumulate: bool,
) {
    use std::arch::aarch64::*;
    unsafe {
        let mut facc = [[vdupq_n_f32(0.0); 4]; R];
        let xq = a.q.as_ptr().add(i * a.k_pad);
        let xs = a.scales.as_ptr().add(i * a.groups);
        for g in 0..a.groups {
            // Lanes of iacc[r][2c] and [2c + 1]: columns 4c..4c+4, two
            // partial sums each.
            let mut iacc = [[vdupq_n_s32(0); 8]; R];
            for kk4 in g * GROUP / 4..(g + 1) * GROUP / 4 {
                let wp = strip.add(kk4 * 64);
                let wv = [
                    vld1q_s8(wp),
                    vld1q_s8(wp.add(16)),
                    vld1q_s8(wp.add(32)),
                    vld1q_s8(wp.add(48)),
                ];
                for r in 0..R {
                    let x4 = (xq.add(r * a.k_pad + kk4 * 4) as *const i32).read_unaligned();
                    let xv = vreinterpretq_s8_s32(vdupq_n_s32(x4));
                    for c in 0..4 {
                        let lo = vmull_s8(vget_low_s8(wv[c]), vget_low_s8(xv));
                        let hi = vmull_high_s8(wv[c], xv);
                        iacc[r][2 * c] = vpadalq_s16(iacc[r][2 * c], lo);
                        iacc[r][2 * c + 1] = vpadalq_s16(iacc[r][2 * c + 1], hi);
                    }
                }
            }
            for r in 0..R {
                let sx = vdupq_n_f32(*xs.add(r * a.groups + g));
                for c in 0..4 {
                    let sums = vpaddq_s32(iacc[r][2 * c], iacc[r][2 * c + 1]);
                    facc[r][c] = vfmaq_f32(facc[r][c], vcvtq_f32_s32(sums), sx);
                }
            }
        }
        let mut tile = [[0f32; 16]; R];
        for r in 0..R {
            for c in 0..4 {
                vst1q_f32(tile[r].as_mut_ptr().add(c * 4), facc[r][c]);
            }
        }
        store_tile(&tile, scales, bp, y, i, j, n, accumulate);
    }
}

/// y[m,n] (+)= x[m,k] @ w[k,n]   (w row-major)
pub fn matmul(x: &[f32], w: &[f32], y: &mut [f32], m: usize, k: usize, n: usize, accumulate: bool) {
    matmul_bias(x, w, None, y, m, k, n, accumulate);
}

/// y[m,n] (+)= x[m,k] @ w[k,n] (+ bias[n])   (w row-major)
pub fn matmul_bias(
    x: &[f32],
    w: &[f32],
    bias: Option<&[f32]>,
    y: &mut [f32],
    m: usize,
    k: usize,
    n: usize,
    accumulate: bool,
) {
    assert!(x.len() >= m * k && w.len() >= k * n && y.len() >= m * n);
    if let Some(b) = bias {
        assert!(b.len() >= n);
    }
    // Split columns into chunks (multiples of 16) for the worker threads.
    let work = m * k * n;
    let threads = if work < 1 << 17 {
        1
    } else {
        pool().current_num_threads().min((n / 32).max(1))
    };
    let chunk = (n.div_ceil(threads) + 15) / 16 * 16;
    let yp = SendPtr(y.as_mut_ptr());
    let run = |j0: usize, j1: usize| {
        let yp = yp;
        // SAFETY: each task writes a disjoint column range [j0, j1) of y.
        unsafe { matmul_cols(x, w, bias, yp.0, m, k, n, j0, j1, accumulate) };
    };
    if threads == 1 {
        run(0, n);
        return;
    }
    pool().scope(|s| {
        let mut j0 = 0;
        while j0 < n {
            let j1 = (j0 + chunk).min(n);
            s.spawn(move |_| run(j0, j1));
            j0 = j1;
        }
    });
}

unsafe fn matmul_cols(
    x: &[f32],
    w: &[f32],
    bias: Option<&[f32]>,
    y: *mut f32,
    m: usize,
    k: usize,
    n: usize,
    j0: usize,
    j1: usize,
    accumulate: bool,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
            unsafe { matmul_avx2(x, w, bias, y, m, k, n, j0, j1, accumulate) };
            return;
        }
    }
    // NEON is part of every aarch64 CPU (phones).
    #[cfg(target_arch = "aarch64")]
    {
        unsafe { matmul_neon(x, w, bias, y, m, k, n, j0, j1, accumulate) };
        return;
    }
    #[allow(unreachable_code)]
    unsafe {
        matmul_generic(x, w, bias, y, m, k, n, j0, j1, accumulate)
    };
}

unsafe fn matmul_generic(
    x: &[f32],
    w: &[f32],
    bias: Option<&[f32]>,
    y: *mut f32,
    m: usize,
    k: usize,
    n: usize,
    j0: usize,
    j1: usize,
    accumulate: bool,
) {
    for i in 0..m {
        for jj in j0..j1 {
            let mut acc = bias.map_or(0.0, |b| b[jj]);
            for kk in 0..k {
                acc += x[i * k + kk] * w[kk * n + jj];
            }
            unsafe {
                let dst = y.add(i * n + jj);
                if accumulate {
                    *dst += acc;
                } else {
                    *dst = acc;
                }
            }
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn matmul_avx2(
    x: &[f32],
    w: &[f32],
    bias: Option<&[f32]>,
    y: *mut f32,
    m: usize,
    k: usize,
    n: usize,
    j0: usize,
    j1: usize,
    accumulate: bool,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    // Register-blocked micro-kernel: R rows x 16 columns of y live in
    // registers while k streams. For multi-block m, pack each KB x 16
    // strip of w into a contiguous L1 buffer once so power-of-2 row
    // strides (e.g. n = 512, 2048) never cause L1 set-conflict misses.
    const KB: usize = 256;
    #[repr(align(32))]
    struct AlignedPack([f32; KB * 16]);
    unsafe {
        let bp = bias.map_or(std::ptr::null(), |b| b.as_ptr());
        let jend = j0 + (j1 - j0) / 16 * 16;
        let mut j = j0;
        #[cfg(target_arch = "x86_64")]
        let pack_threshold = 6;
        #[cfg(target_arch = "x86")]
        let pack_threshold = 2;
        if m > pack_threshold && k > 0 {
            let mut wpack = AlignedPack([0f32; KB * 16]);
            let mut k0 = 0;
            while k0 < k {
                let kb = (k - k0).min(KB);
                let first_k = k0 == 0;
                let load_y = accumulate || !first_k;
                let bp_k = if first_k { bp } else { std::ptr::null() };
                j = j0;
                while j < jend {
                    let mut pp = wpack.0.as_mut_ptr();
                    let pf_stride = n * 4;
                    for kk in 0..kb {
                        let wp = w.as_ptr().add((k0 + kk) * n + j);
                        if kk + 4 < kb {
                            _mm_prefetch(wp.add(pf_stride) as *const i8, _MM_HINT_T0);
                        }
                        _mm256_store_ps(pp, _mm256_loadu_ps(wp));
                        _mm256_store_ps(pp.add(8), _mm256_loadu_ps(wp.add(8)));
                        pp = pp.add(16);
                    }
                    let mut i = 0;
                    #[cfg(target_arch = "x86_64")]
                    while i < m {
                        match (m - i, load_y) {
                            (1, false) => micro_packed::<1, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (2, false) => micro_packed::<2, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (3, false) => micro_packed::<3, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (4, false) => micro_packed::<4, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (5, false) => micro_packed::<5, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (_, false) => micro_packed::<6, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (1, true) => micro_packed::<1, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (2, true) => micro_packed::<2, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (3, true) => micro_packed::<3, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (4, true) => micro_packed::<4, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (5, true) => micro_packed::<5, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (_, true) => micro_packed::<6, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                        }
                        i += 6;
                    }
                    #[cfg(target_arch = "x86")]
                    while i < m {
                        match (m - i, load_y) {
                            (1, false) => micro_packed::<1, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (_, false) => micro_packed::<2, false>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (1, true) => micro_packed::<1, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                            (_, true) => micro_packed::<2, true>(x, wpack.0.as_ptr(), bp_k, y, i, j, k0, kb, k, n),
                        }
                        i += 2;
                    }
                    j += 16;
                }
                k0 += kb;
            }
        } else {
            while j < jend {
                let mut i = 0;
                #[cfg(target_arch = "x86_64")]
                while i < m {
                    match (m - i, accumulate) {
                        (1, false) => micro::<1, false>(x, w, bp, y, i, j, k, n),
                        (2, false) => micro::<2, false>(x, w, bp, y, i, j, k, n),
                        (3, false) => micro::<3, false>(x, w, bp, y, i, j, k, n),
                        (4, false) => micro::<4, false>(x, w, bp, y, i, j, k, n),
                        (5, false) => micro::<5, false>(x, w, bp, y, i, j, k, n),
                        (_, false) => micro::<6, false>(x, w, bp, y, i, j, k, n),
                        (1, true) => micro::<1, true>(x, w, bp, y, i, j, k, n),
                        (2, true) => micro::<2, true>(x, w, bp, y, i, j, k, n),
                        (3, true) => micro::<3, true>(x, w, bp, y, i, j, k, n),
                        (4, true) => micro::<4, true>(x, w, bp, y, i, j, k, n),
                        (5, true) => micro::<5, true>(x, w, bp, y, i, j, k, n),
                        (_, true) => micro::<6, true>(x, w, bp, y, i, j, k, n),
                    }
                    i += 6;
                }
                #[cfg(target_arch = "x86")]
                while i < m {
                    match (m - i, accumulate) {
                        (1, false) => micro::<1, false>(x, w, bp, y, i, j, k, n),
                        (_, false) => micro::<2, false>(x, w, bp, y, i, j, k, n),
                        (1, true) => micro::<1, true>(x, w, bp, y, i, j, k, n),
                        (_, true) => micro::<2, true>(x, w, bp, y, i, j, k, n),
                    }
                    i += 2;
                }
                j += 16;
            }
        }
        matmul_generic(x, w, bias, y, m, k, n, jend, j1, accumulate);
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn micro_packed<const R: usize, const ACCUM: bool>(
    x: &[f32],
    wpack: *const f32,
    bp: *const f32,
    y: *mut f32,
    i: usize,
    j: usize,
    k0: usize,
    kb: usize,
    k: usize,
    n: usize,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    unsafe {
        let (b0, b1) = if bp.is_null() {
            (_mm256_setzero_ps(), _mm256_setzero_ps())
        } else {
            (_mm256_loadu_ps(bp.add(j)), _mm256_loadu_ps(bp.add(j + 8)))
        };
        let mut acc0 = [b0; R];
        let mut acc1 = [b1; R];
        let xp = x.as_ptr().add(i * k + k0);
        let mut wp = wpack;
        let mut kk = 0;
        while kk + 2 <= kb {
            let w0a = _mm256_load_ps(wp);
            let w1a = _mm256_load_ps(wp.add(8));
            let w0b = _mm256_load_ps(wp.add(16));
            let w1b = _mm256_load_ps(wp.add(24));
            for r in 0..R {
                let aa = _mm256_broadcast_ss(&*xp.add(r * k + kk));
                acc0[r] = _mm256_fmadd_ps(aa, w0a, acc0[r]);
                acc1[r] = _mm256_fmadd_ps(aa, w1a, acc1[r]);
                let ab = _mm256_broadcast_ss(&*xp.add(r * k + kk + 1));
                acc0[r] = _mm256_fmadd_ps(ab, w0b, acc0[r]);
                acc1[r] = _mm256_fmadd_ps(ab, w1b, acc1[r]);
            }
            wp = wp.add(32);
            kk += 2;
        }
        while kk < kb {
            let w0 = _mm256_load_ps(wp);
            let w1 = _mm256_load_ps(wp.add(8));
            for r in 0..R {
                let a = _mm256_broadcast_ss(&*xp.add(r * k + kk));
                acc0[r] = _mm256_fmadd_ps(a, w0, acc0[r]);
                acc1[r] = _mm256_fmadd_ps(a, w1, acc1[r]);
            }
            wp = wp.add(16);
            kk += 1;
        }
        for r in 0..R {
            let yp = y.add((i + r) * n + j);
            if ACCUM {
                _mm256_storeu_ps(yp, _mm256_add_ps(_mm256_loadu_ps(yp), acc0[r]));
                _mm256_storeu_ps(yp.add(8), _mm256_add_ps(_mm256_loadu_ps(yp.add(8)), acc1[r]));
            } else {
                _mm256_storeu_ps(yp, acc0[r]);
                _mm256_storeu_ps(yp.add(8), acc1[r]);
            }
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn micro<const R: usize, const ACCUM: bool>(
    x: &[f32],
    w: &[f32],
    bp: *const f32,
    y: *mut f32,
    i: usize,
    j: usize,
    k: usize,
    n: usize,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    unsafe {
        let (b0, b1) = if bp.is_null() {
            (_mm256_setzero_ps(), _mm256_setzero_ps())
        } else {
            (_mm256_loadu_ps(bp.add(j)), _mm256_loadu_ps(bp.add(j + 8)))
        };
        let mut acc0 = [b0; R];
        let mut acc1 = [b1; R];
        let xp = x.as_ptr().add(i * k);
        let pf_stride = n * 4;
        for kk in 0..k {
            let wp = w.as_ptr().add(kk * n + j);
            if kk + 4 < k {
                _mm_prefetch(wp.add(pf_stride) as *const i8, _MM_HINT_T0);
            }
            let w0 = _mm256_loadu_ps(wp);
            let w1 = _mm256_loadu_ps(wp.add(8));
            for r in 0..R {
                let a = _mm256_broadcast_ss(&*xp.add(r * k + kk));
                acc0[r] = _mm256_fmadd_ps(a, w0, acc0[r]);
                acc1[r] = _mm256_fmadd_ps(a, w1, acc1[r]);
            }
        }
        for r in 0..R {
            let yp = y.add((i + r) * n + j);
            if ACCUM {
                _mm256_storeu_ps(yp, _mm256_add_ps(_mm256_loadu_ps(yp), acc0[r]));
                _mm256_storeu_ps(yp.add(8), _mm256_add_ps(_mm256_loadu_ps(yp.add(8)), acc1[r]));
            } else {
                _mm256_storeu_ps(yp, acc0[r]);
                _mm256_storeu_ps(yp.add(8), acc1[r]);
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn matmul_neon(
    x: &[f32],
    w: &[f32],
    bias: Option<&[f32]>,
    y: *mut f32,
    m: usize,
    k: usize,
    n: usize,
    j0: usize,
    j1: usize,
    accumulate: bool,
) {
    // As matmul_avx2: R rows x 16 columns of y in registers (4 x 4 lanes);
    // aarch64 has 32 vector registers, enough for 6 rows.
    unsafe {
        let bp = bias.map_or(std::ptr::null(), |b| b.as_ptr());
        let jend = j0 + (j1 - j0) / 16 * 16;
        let mut j = j0;
        while j < jend {
            let mut i = 0;
            while i < m {
                match (m - i, accumulate) {
                    (1, false) => micro_neon::<1, false>(x, w, bp, y, i, j, k, n),
                    (2, false) => micro_neon::<2, false>(x, w, bp, y, i, j, k, n),
                    (3, false) => micro_neon::<3, false>(x, w, bp, y, i, j, k, n),
                    (4, false) => micro_neon::<4, false>(x, w, bp, y, i, j, k, n),
                    (5, false) => micro_neon::<5, false>(x, w, bp, y, i, j, k, n),
                    (_, false) => micro_neon::<6, false>(x, w, bp, y, i, j, k, n),
                    (1, true) => micro_neon::<1, true>(x, w, bp, y, i, j, k, n),
                    (2, true) => micro_neon::<2, true>(x, w, bp, y, i, j, k, n),
                    (3, true) => micro_neon::<3, true>(x, w, bp, y, i, j, k, n),
                    (4, true) => micro_neon::<4, true>(x, w, bp, y, i, j, k, n),
                    (5, true) => micro_neon::<5, true>(x, w, bp, y, i, j, k, n),
                    (_, true) => micro_neon::<6, true>(x, w, bp, y, i, j, k, n),
                }
                i += 6;
            }
            j += 16;
        }
        matmul_generic(x, w, bias, y, m, k, n, jend, j1, accumulate);
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn micro_neon<const R: usize, const ACCUM: bool>(
    x: &[f32],
    w: &[f32],
    bp: *const f32,
    y: *mut f32,
    i: usize,
    j: usize,
    k: usize,
    n: usize,
) {
    use std::arch::aarch64::*;
    unsafe {
        let init = if bp.is_null() {
            [vdupq_n_f32(0.0); 4]
        } else {
            let p = bp.add(j);
            [vld1q_f32(p), vld1q_f32(p.add(4)), vld1q_f32(p.add(8)), vld1q_f32(p.add(12))]
        };
        let mut acc = [init; R];
        let xp = x.as_ptr().add(i * k);
        for kk in 0..k {
            let wp = w.as_ptr().add(kk * n + j);
            let wv = [vld1q_f32(wp), vld1q_f32(wp.add(4)), vld1q_f32(wp.add(8)), vld1q_f32(wp.add(12))];
            for r in 0..R {
                let a = vdupq_n_f32(*xp.add(r * k + kk));
                for c in 0..4 {
                    acc[r][c] = vfmaq_f32(acc[r][c], a, wv[c]);
                }
            }
        }
        for r in 0..R {
            let yp = y.add((i + r) * n + j);
            for c in 0..4 {
                let p = yp.add(c * 4);
                if ACCUM {
                    vst1q_f32(p, vaddq_f32(vld1q_f32(p), acc[r][c]));
                } else {
                    vst1q_f32(p, acc[r][c]);
                }
            }
        }
    }
}

/// Vector dot product `sum_i a[i] * b[i]`.
#[inline]
pub(crate) fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: AVX2+FMA checked above and slices have equal length.
        return unsafe { dot_avx2(a, b) };
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// `out[i] += w * v[i]`
#[inline]
pub(crate) fn axpy_f32(out: &mut [f32], v: &[f32], w: f32) {
    debug_assert_eq!(out.len(), v.len());
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: AVX2+FMA checked above and slices have equal length.
        unsafe { axpy_avx2(out, v, w) };
        return;
    }
    for (o, &val) in out.iter_mut().zip(v) {
        *o += w * val;
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_avx2(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    let len = a.len();
    let mut i = 0;
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();
    unsafe {
        let ap = a.as_ptr();
        let bp = b.as_ptr();
        while i + 16 <= len {
            acc0 = _mm256_fmadd_ps(_mm256_loadu_ps(ap.add(i)), _mm256_loadu_ps(bp.add(i)), acc0);
            acc1 = _mm256_fmadd_ps(
                _mm256_loadu_ps(ap.add(i + 8)),
                _mm256_loadu_ps(bp.add(i + 8)),
                acc1,
            );
            i += 16;
        }
        acc0 = _mm256_add_ps(acc0, acc1);
        while i + 8 <= len {
            acc0 = _mm256_fmadd_ps(_mm256_loadu_ps(ap.add(i)), _mm256_loadu_ps(bp.add(i)), acc0);
            i += 8;
        }
        let hi = _mm256_extractf128_ps(acc0, 1);
        let lo = _mm256_castps256_ps128(acc0);
        let sum128 = _mm_add_ps(lo, hi);
        let shuf = _mm_movehdup_ps(sum128);
        let sums = _mm_add_ps(sum128, shuf);
        let shuf2 = _mm_movehl_ps(sums, sums);
        let mut total = _mm_cvtss_f32(_mm_add_ss(sums, shuf2));
        while i < len {
            total += *ap.add(i) * *bp.add(i);
            i += 1;
        }
        total
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpy_avx2(out: &mut [f32], v: &[f32], w: f32) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    let len = out.len();
    let mut i = 0;
    let wv = _mm256_set1_ps(w);
    unsafe {
        let op = out.as_mut_ptr();
        let vp = v.as_ptr();
        while i + 16 <= len {
            let o0 = _mm256_loadu_ps(op.add(i));
            let o1 = _mm256_loadu_ps(op.add(i + 8));
            _mm256_storeu_ps(op.add(i), _mm256_fmadd_ps(wv, _mm256_loadu_ps(vp.add(i)), o0));
            _mm256_storeu_ps(
                op.add(i + 8),
                _mm256_fmadd_ps(wv, _mm256_loadu_ps(vp.add(i + 8)), o1),
            );
            i += 16;
        }
        while i + 8 <= len {
            let o0 = _mm256_loadu_ps(op.add(i));
            _mm256_storeu_ps(op.add(i), _mm256_fmadd_ps(wv, _mm256_loadu_ps(vp.add(i)), o0));
            i += 8;
        }
        while i < len {
            *op.add(i) += w * *vp.add(i);
            i += 1;
        }
    }
}

/// Fast vectorized `exp(x)` for 8 f32 lanes using Cody-Waite range reduction
/// and a degree-5 minimax polynomial. Accurate to `< 1e-6` relative error.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn exp_ps_avx2(x: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let x = _mm256_max_ps(_mm256_min_ps(x, _mm256_set1_ps(88.376_26)), _mm256_set1_ps(-88.376_26));
    let log2e = _mm256_set1_ps(std::f32::consts::LOG2_E);
    let fx = _mm256_round_ps(_mm256_mul_ps(x, log2e), _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC);
    // Cody-Waite range reduction: r = x - fx * ln2_hi - fx * ln2_lo
    let ln2_hi = _mm256_set1_ps(0.693_359_4);
    let ln2_lo = _mm256_set1_ps(-2.121_944_4e-4);
    let r = _mm256_fnmadd_ps(fx, ln2_lo, _mm256_fnmadd_ps(fx, ln2_hi, x));
    let mut p = _mm256_set1_ps(1.388_888_9e-3);
    p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(8.333_334e-3));
    p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(4.166_666_8e-2));
    p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(1.666_666_7e-1));
    p = _mm256_fmadd_ps(p, r, _mm256_set1_ps(0.5));
    p = _mm256_fmadd_ps(p, _mm256_mul_ps(r, r), _mm256_add_ps(r, _mm256_set1_ps(1.0)));
    let k = _mm256_cvtps_epi32(fx);
    let pow2k = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_add_epi32(k, _mm256_set1_epi32(127)), 23));
    _mm256_mul_ps(p, pow2k)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn hsum256_ps(v: std::arch::x86_64::__m256) -> f32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extractf128_ps(v, 1);
    let lo = _mm256_castps256_ps128(v);
    let sum128 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehdup_ps(sum128);
    let sums = _mm_add_ps(sum128, shuf);
    let shuf2 = _mm_movehl_ps(sums, sums);
    _mm_cvtss_f32(_mm_add_ss(sums, shuf2))
}

/// In-place GPT-2 GELU (`x / (1 + exp(-2 * sqrt(2/pi) * (x + 0.044715 * x^3)))`).
pub(crate) fn gelu_f32(v: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        unsafe { gelu_avx2(v) };
        return;
    }
    const C: f32 = -1.595_769_2;
    for x in v {
        let exponent = C * (*x + 0.044715 * *x * *x * *x);
        *x /= 1.0 + exponent.exp();
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gelu_avx2(v: &mut [f32]) {
    use std::arch::x86_64::*;
    const C: f32 = -1.595_769_2;
    let c_vec = _mm256_set1_ps(C);
    let k_vec = _mm256_set1_ps(0.044715);
    let one = _mm256_set1_ps(1.0);
    let len = v.len();
    let ptr = v.as_mut_ptr();
    let mut i = 0;
    unsafe {
        while i + 8 <= len {
            let x = _mm256_loadu_ps(ptr.add(i));
            let x2 = _mm256_mul_ps(x, x);
            let x3 = _mm256_mul_ps(x2, x);
            let inner = _mm256_fmadd_ps(k_vec, x3, x);
            let exp_val = exp_ps_avx2(_mm256_mul_ps(c_vec, inner));
            let res = _mm256_div_ps(x, _mm256_add_ps(one, exp_val));
            _mm256_storeu_ps(ptr.add(i), res);
            i += 8;
        }
        while i < len {
            let x = *ptr.add(i);
            let exponent = C * (x + 0.044715 * x * x * x);
            *ptr.add(i) = x / (1.0 + exponent.exp());
            i += 1;
        }
    }
}

/// Returns `(max(logits), ln(sum(exp(logits - max))))`.
pub(crate) fn log_normalizer_f32(logits: &[f32]) -> (f32, f32) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        return unsafe { log_normalizer_avx2(logits) };
    }
    let mx = logits.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = logits.iter().map(|v| (v - mx).exp()).sum();
    (mx, sum.ln())
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn log_normalizer_avx2(logits: &[f32]) -> (f32, f32) {
    use std::arch::x86_64::*;
    let len = logits.len();
    let ptr = logits.as_ptr();
    let mut i = 0;
    let mut vmax0 = _mm256_set1_ps(f32::NEG_INFINITY);
    let mut vmax1 = _mm256_set1_ps(f32::NEG_INFINITY);
    unsafe {
        while i + 16 <= len {
            vmax0 = _mm256_max_ps(vmax0, _mm256_loadu_ps(ptr.add(i)));
            vmax1 = _mm256_max_ps(vmax1, _mm256_loadu_ps(ptr.add(i + 8)));
            i += 16;
        }
        vmax0 = _mm256_max_ps(vmax0, vmax1);
        while i + 8 <= len {
            vmax0 = _mm256_max_ps(vmax0, _mm256_loadu_ps(ptr.add(i)));
            i += 8;
        }
        let hi = _mm256_extractf128_ps(vmax0, 1);
        let lo = _mm256_castps256_ps128(vmax0);
        let m128 = _mm_max_ps(lo, hi);
        let m64 = _mm_max_ps(m128, _mm_movehl_ps(m128, m128));
        let m32 = _mm_max_ss(m64, _mm_shuffle_ps(m64, m64, 1));
        let mut mx = _mm_cvtss_f32(m32);
        while i < len {
            mx = mx.max(*ptr.add(i));
            i += 1;
        }

        let vmx = _mm256_set1_ps(mx);
        let mut sum0 = _mm256_setzero_ps();
        let mut sum1 = _mm256_setzero_ps();
        let mut j = 0;
        while j + 16 <= len {
            let e0 = exp_ps_avx2(_mm256_sub_ps(_mm256_loadu_ps(ptr.add(j)), vmx));
            let e1 = exp_ps_avx2(_mm256_sub_ps(_mm256_loadu_ps(ptr.add(j + 8)), vmx));
            sum0 = _mm256_add_ps(sum0, e0);
            sum1 = _mm256_add_ps(sum1, e1);
            j += 16;
        }
        sum0 = _mm256_add_ps(sum0, sum1);
        while j + 8 <= len {
            let e0 = exp_ps_avx2(_mm256_sub_ps(_mm256_loadu_ps(ptr.add(j)), vmx));
            sum0 = _mm256_add_ps(sum0, e0);
            j += 8;
        }
        let mut sum = hsum256_ps(sum0);
        while j < len {
            sum += (*ptr.add(j) - mx).exp();
            j += 1;
        }
        (mx, sum.ln())
    }
}

/// Row-wise LayerNorm across `x` (`[rows, e]`) into `out`.
pub(crate) fn layer_norm_f32(x: &[f32], w: &[f32], b: &[f32], eps: f32, out: &mut [f32]) {
    assert!(b.len() >= w.len());
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        unsafe { layer_norm_avx2(x, w, b, eps, out) };
        return;
    }
    let e = w.len();
    for (xr, or) in x.chunks_exact(e).zip(out.chunks_exact_mut(e)) {
        let mean = xr.iter().sum::<f32>() / e as f32;
        let var = xr.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / e as f32;
        let inv = 1.0 / (var + eps).sqrt();
        for i in 0..e {
            or[i] = (xr[i] - mean) * inv * w[i] + b[i];
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn layer_norm_avx2(x: &[f32], w: &[f32], b: &[f32], eps: f32, out: &mut [f32]) {
    use std::arch::x86_64::*;
    let e = w.len();
    let inv_e = 1.0 / e as f32;
    let wp = w.as_ptr();
    let bp = b.as_ptr();
    for (xr, or) in x.chunks_exact(e).zip(out.chunks_exact_mut(e)) {
        unsafe {
            let xp = xr.as_ptr();
            let op = or.as_mut_ptr();
            let mut s0 = _mm256_setzero_ps();
            let mut s1 = _mm256_setzero_ps();
            let mut i = 0;
            while i + 16 <= e {
                s0 = _mm256_add_ps(s0, _mm256_loadu_ps(xp.add(i)));
                s1 = _mm256_add_ps(s1, _mm256_loadu_ps(xp.add(i + 8)));
                i += 16;
            }
            s0 = _mm256_add_ps(s0, s1);
            while i + 8 <= e {
                s0 = _mm256_add_ps(s0, _mm256_loadu_ps(xp.add(i)));
                i += 8;
            }
            let mut sum = hsum256_ps(s0);
            while i < e {
                sum += *xp.add(i);
                i += 1;
            }
            let mean = sum * inv_e;
            let vmean = _mm256_set1_ps(mean);
            let mut v0 = _mm256_setzero_ps();
            let mut v1 = _mm256_setzero_ps();
            let mut i = 0;
            while i + 16 <= e {
                let d0 = _mm256_sub_ps(_mm256_loadu_ps(xp.add(i)), vmean);
                let d1 = _mm256_sub_ps(_mm256_loadu_ps(xp.add(i + 8)), vmean);
                v0 = _mm256_fmadd_ps(d0, d0, v0);
                v1 = _mm256_fmadd_ps(d1, d1, v1);
                i += 16;
            }
            v0 = _mm256_add_ps(v0, v1);
            while i + 8 <= e {
                let d0 = _mm256_sub_ps(_mm256_loadu_ps(xp.add(i)), vmean);
                v0 = _mm256_fmadd_ps(d0, d0, v0);
                i += 8;
            }
            let mut var_sum = hsum256_ps(v0);
            while i < e {
                let d = *xp.add(i) - mean;
                var_sum += d * d;
                i += 1;
            }
            let inv = 1.0 / (var_sum * inv_e + eps).sqrt();
            let vinv = _mm256_set1_ps(inv);
            let mut i = 0;
            while i + 8 <= e {
                let d = _mm256_mul_ps(_mm256_sub_ps(_mm256_loadu_ps(xp.add(i)), vmean), vinv);
                let y = _mm256_fmadd_ps(d, _mm256_loadu_ps(wp.add(i)), _mm256_loadu_ps(bp.add(i)));
                _mm256_storeu_ps(op.add(i), y);
                i += 8;
            }
            while i < e {
                *op.add(i) = (*xp.add(i) - mean) * inv * *wp.add(i) + *bp.add(i);
                i += 1;
            }
        }
    }
}

/// Computes multi-head attention for a single token row `i`, dispatching SIMD
/// once per row instead of on every head/key dot product.
#[allow(clippy::too_many_arguments)]
pub(crate) fn attention_row_f32(
    qkv: &[f32],
    kc: &[f32],
    vc: &[f32],
    anc_i: &[usize],
    past: usize,
    e: usize,
    nh: usize,
    hd: usize,
    scale: f32,
    i: usize,
    att_row: &mut [f32],
    row_scores: &mut [f32],
) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        unsafe {
            attention_row_avx2(qkv, kc, vc, anc_i, past, e, nh, hd, scale, i, att_row, row_scores)
        };
        return;
    }
    let n_ctx = past + anc_i.len();
    for hh in 0..nh {
        let off = hh * hd;
        let q = &qkv[i * 3 * e + off..][..hd];
        let mut mx = f32::NEG_INFINITY;
        for j in 0..n_ctx {
            let k: &[f32] = if j < past {
                &kc[j * e + off..][..hd]
            } else {
                &qkv[anc_i[j - past] * 3 * e + e + off..][..hd]
            };
            let s = dot_f32(q, k) * scale;
            row_scores[j] = s;
            mx = mx.max(s);
        }
        let mut sum = 0.0;
        for s in &mut row_scores[..n_ctx] {
            *s = (*s - mx).exp();
            sum += *s;
        }
        let out = &mut att_row[off..][..hd];
        out.fill(0.0);
        let inv_sum = sum.recip();
        for j in 0..n_ctx {
            let w = row_scores[j] * inv_sum;
            let v: &[f32] = if j < past {
                &vc[j * e + off..][..hd]
            } else {
                &qkv[anc_i[j - past] * 3 * e + 2 * e + off..][..hd]
            };
            axpy_f32(out, v, w);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn attention_row_avx2(
    qkv: &[f32],
    kc: &[f32],
    vc: &[f32],
    anc_i: &[usize],
    past: usize,
    e: usize,
    nh: usize,
    hd: usize,
    scale: f32,
    i: usize,
    att_row: &mut [f32],
    row_scores: &mut [f32],
) {
    use std::arch::x86_64::*;
    let n_ctx = past + anc_i.len();
    let q_base = i * 3 * e;
    for hh in 0..nh {
        let off = hh * hd;
        let q = &qkv[q_base + off..][..hd];
        let mut mx = f32::NEG_INFINITY;
        for j in 0..n_ctx {
            let k: &[f32] = if j < past {
                &kc[j * e + off..][..hd]
            } else {
                &qkv[anc_i[j - past] * 3 * e + e + off..][..hd]
            };
            let s = unsafe { dot_avx2(q, k) } * scale;
            row_scores[j] = s;
            mx = mx.max(s);
        }
        let vmx = _mm256_set1_ps(mx);
        let mut sum_vec = _mm256_setzero_ps();
        let sp = row_scores.as_mut_ptr();
        let mut j = 0;
        unsafe {
            while j + 8 <= n_ctx {
                let ev = exp_ps_avx2(_mm256_sub_ps(_mm256_loadu_ps(sp.add(j)), vmx));
                _mm256_storeu_ps(sp.add(j), ev);
                sum_vec = _mm256_add_ps(sum_vec, ev);
                j += 8;
            }
            let mut sum = hsum256_ps(sum_vec);
            while j < n_ctx {
                let ev = (*sp.add(j) - mx).exp();
                *sp.add(j) = ev;
                sum += ev;
                j += 1;
            }
            let out = &mut att_row[off..][..hd];
            out.fill(0.0);
            let inv_sum = sum.recip();
            for j in 0..n_ctx {
                let w = *sp.add(j) * inv_sum;
                let v: &[f32] = if j < past {
                    &vc[j * e + off..][..hd]
                } else {
                    &qkv[anc_i[j - past] * 3 * e + 2 * e + off..][..hd]
                };
                axpy_avx2(out, v, w);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Kernel =
        unsafe fn(&QuantizedRows, &Q8Matrix, *const f32, *mut f32, usize, usize, usize, bool);

    /// Every integer kernel this CPU can run, the portable one included.
    fn kernels() -> Vec<(&'static str, Kernel)> {
        let mut all: Vec<(&'static str, Kernel)> = vec![("generic", matmul_q8_generic)];
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
        {
            all.push(("avx2", matmul_q8_avx2));
        }
        #[cfg(target_arch = "aarch64")]
        {
            all.push(("neon", matmul_q8_neon));
            if std::arch::is_aarch64_feature_detected!("dotprod") {
                all.push(("neon-dotprod", matmul_q8_dotprod));
            }
        }
        all
    }

    fn test_matrix(m: usize, k: usize, n: usize) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        // Includes an outlier column of activations, as in GPT-2.
        let x = (0..m * k)
            .map(|i| {
                let v = ((i * 7 % 13) as f32 - 6.0) / 7.0;
                if i % k == 5 { v * 40.0 } else { v }
            })
            .collect();
        let w = (0..k * n)
            .map(|i| ((i * 11 % 17) as f32 - 8.0) / 9.0)
            .collect();
        let b = (0..n).map(|i| ((i * 5 % 11) as f32 - 5.0) / 10.0).collect();
        (x, w, b)
    }

    // The row counts cover every tile height. k = 65 and 200 leave a partial
    // group; n = 37 and 300 leave a partial strip.
    const SHAPES: [(usize, usize, usize); 8] = [
        (1, 1, 37),
        (1, 64, 37),
        (2, 65, 37),
        (3, 128, 16),
        (4, 200, 37),
        (7, 64, 48),
        (13, 130, 37),
        // Large enough to split across workers.
        (5, 512, 300),
    ];

    #[test]
    fn q8_kernels_match_the_integer_reference() {
        for (m, k, n) in SHAPES {
            let (x, w, b) = test_matrix(m, k, n);
            let q = Q8Matrix::from_f32(&w, k, n);
            let mut a = QuantizedRows::default();
            a.quantize(&x, m, k);
            let reference = |i: usize, j: usize| -> f64 {
                let (xq, xs) = a.row(i);
                let mut sum = 0f64;
                for (g, &sx) in xs.iter().enumerate() {
                    let dot: i64 = (g * GROUP..((g + 1) * GROUP).min(k))
                        .map(|kk| i64::from(xq[kk]) * i64::from(q.weight(kk, j)))
                        .sum();
                    sum += dot as f64 * f64::from(sx);
                }
                sum * f64::from(q.scales()[j])
            };
            for (name, kernel) in kernels() {
                let mut y = vec![1.0f32; m * n];
                let mut yb = vec![99.0f32; m * n];
                unsafe {
                    kernel(
                        &a,
                        &q,
                        std::ptr::null(),
                        y.as_mut_ptr(),
                        m,
                        0,
                        q.n_blocks,
                        true,
                    );
                    kernel(&a, &q, b.as_ptr(), yb.as_mut_ptr(), m, 0, q.n_blocks, false);
                }
                for i in 0..m {
                    for j in 0..n {
                        let want = reference(i, j);
                        let tolerance = 1e-5 * (1.0 + want.abs());
                        let got = f64::from(y[i * n + j]) - 1.0;
                        assert!(
                            (got - want).abs() < tolerance,
                            "{name} {m}x{k}x{n} {i},{j}: {got} vs {want}"
                        );
                        let got = f64::from(yb[i * n + j]) - f64::from(b[j]);
                        assert!(
                            (got - want).abs() < tolerance,
                            "{name} bias {m}x{k}x{n} {i},{j}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn q8_matmul_stays_close_to_the_float_product() {
        for (m, k, n) in SHAPES {
            let (x, w, b) = test_matrix(m, k, n);
            let q = Q8Matrix::from_f32(&w, k, n);
            let mut y = vec![0f32; m * n];
            matmul_q8_bias(&x, &q, Some(&b), &mut y, m, false);
            for i in 0..m {
                let row = &x[i * k..(i + 1) * k];
                let norm: f32 = row.iter().map(|v| v.abs()).sum();
                for j in 0..n {
                    let exact: f32 = b[j] + (0..k).map(|kk| row[kk] * w[kk * n + j]).sum::<f32>();
                    // Each weight and activation is off by at most half a step.
                    assert!(
                        (y[i * n + j] - exact).abs() < 0.02 * norm,
                        "{m}x{k}x{n} {i},{j}"
                    );
                }
            }
        }
    }

    #[test]
    fn matmul_matches_naive() {
        let (m, k, n) = (7, 37, 300);
        let x: Vec<f32> = (0..m * k).map(|i| ((i * 7 % 13) as f32 - 6.0) / 7.0).collect();
        let w: Vec<f32> = (0..k * n).map(|i| ((i * 11 % 17) as f32 - 8.0) / 9.0).collect();
        let b: Vec<f32> = (0..n).map(|i| ((i * 5 % 11) as f32 - 5.0) / 10.0).collect();
        let mut y = vec![1.0f32; m * n];
        matmul(&x, &w, &mut y, m, k, n, true);
        let mut yb = vec![99.0f32; m * n];
        matmul_bias(&x, &w, Some(&b), &mut yb, m, k, n, false);
        for i in 0..m {
            for j in 0..n {
                let prod: f32 = (0..k).map(|kk| x[i * k + kk] * w[kk * n + j]).sum();
                assert!((y[i * n + j] - (1.0 + prod)).abs() < 1e-3, "{i},{j}");
                assert!((yb[i * n + j] - (b[j] + prod)).abs() < 1e-3, "bias {i},{j}");
            }
        }
        let a: Vec<f32> = (0..64).map(|i| (i as f32 - 32.0) * 0.1).collect();
        let bv: Vec<f32> = (0..64).map(|i| ((i * 3 % 19) as f32 - 9.0) * 0.2).collect();
        let want_dot: f32 = a.iter().zip(&bv).map(|(p, q)| p * q).sum();
        assert!((dot_f32(&a, &bv) - want_dot).abs() < 1e-4);
        let mut out = a.clone();
        axpy_f32(&mut out, &bv, 0.75);
        for i in 0..64 {
            assert!((out[i] - (a[i] + 0.75 * bv[i])).abs() < 1e-5);
        }

        // Verify SIMD GELU, log_normalizer, and layer_norm against scalar reference.
        let mut g: Vec<f32> = (-20..=20).map(|i| i as f32 * 0.4).collect();
        let g_orig = g.clone();
        gelu_f32(&mut g);
        for (&x, &y) in g_orig.iter().zip(&g) {
            let expected = 0.5 * x * (1.0 + (0.797_884_6 * (x + 0.044715 * x * x * x)).tanh());
            assert!((y - expected).abs() < 2e-5, "gelu({x}): {y} vs {expected}");
        }

        let logits: Vec<f32> = (0..137).map(|i| ((i * 13 % 29) as f32 - 14.0) * 0.35).collect();
        let (mx, lse) = log_normalizer_f32(&logits);
        let ref_mx = logits.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let ref_lse: f32 = logits.iter().map(|v| (v - ref_mx).exp()).sum::<f32>().ln();
        assert!((mx - ref_mx).abs() < 1e-6);
        assert!((lse - ref_lse).abs() < 2e-5, "lse: {lse} vs {ref_lse}");

        let w_ln: Vec<f32> = (0..67).map(|i| 0.5 + (i % 7) as f32 * 0.1).collect();
        let b_ln: Vec<f32> = (0..67).map(|i| -0.3 + (i % 5) as f32 * 0.15).collect();
        let x_ln: Vec<f32> = (0..67 * 2).map(|i| ((i * 7 % 23) as f32 - 11.0) * 0.25).collect();
        let mut out_ln = vec![0f32; x_ln.len()];
        layer_norm_f32(&x_ln, &w_ln, &b_ln, 1e-5, &mut out_ln);
        for row in 0..2 {
            let xr = &x_ln[row * 67..(row + 1) * 67];
            let or = &out_ln[row * 67..(row + 1) * 67];
            let mean = xr.iter().sum::<f32>() / 67.0;
            let var = xr.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / 67.0;
            let inv = 1.0 / (var + 1e-5).sqrt();
            for i in 0..67 {
                let want = (xr[i] - mean) * inv * w_ln[i] + b_ln[i];
                assert!((or[i] - want).abs() < 1e-4, "ln[{row},{i}]: {} vs {want}", or[i]);
            }
        }
    }
}
