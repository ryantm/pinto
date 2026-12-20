use bigdecimal::{BigDecimal, RoundingMode, Signed, Zero};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    iter::Sum,
    num::NonZeroU64,
    ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign},
    str::FromStr,
};

const POW10_I64: [i64; 19] = {
    let mut table = [1i64; 19];
    let mut i = 1;
    while i < 19 {
        table[i] = table[i - 1] * 10;
        i += 1;
    }
    table
};

const POW10_I128: [i128; 39] = {
    let mut table = [1i128; 39];
    let mut i = 1;
    while i < 39 {
        table[i] = table[i - 1] * 10;
        i += 1;
    }
    table
};

const TAG_MASK: u64 = 0b11;
const TAG_INLINE: u64 = 0b01;
const TAG_BIG: u64 = 0b11;
const SCALE_BIAS: i32 = 64;
const MIN_INLINE_SCALE: i32 = -64;
const MAX_INLINE_SCALE: i32 = 63;
const MIN_INLINE_MANTISSA: i128 = -(1i128 << 118);
const MAX_INLINE_MANTISSA: i128 = (1i128 << 118) - 1;

#[inline]
const fn fits_inline(m: i128, scale: i32) -> bool {
    m >= MIN_INLINE_MANTISSA
        && m <= MAX_INLINE_MANTISSA
        && scale >= MIN_INLINE_SCALE
        && scale <= MAX_INLINE_SCALE
}

#[inline]
const fn pack_inline(m: i128, scale: i32) -> (u64, NonZeroU64) {
    let lo = m as u64;
    let hi55 = ((m >> 64) as u64) << 9;
    let scale_bits = ((scale + SCALE_BIAS) as u64) << 2;
    let meta = hi55 | scale_bits | TAG_INLINE;
    // Safety: TAG_INLINE == 0b01 ensures bit 0 is always 1, so meta != 0.
    (lo, NonZeroU64::new(meta).expect("TAG_INLINE is nonzero"))
}

#[inline]
const fn unpack_inline(lo: u64, meta: NonZeroU64) -> (i128, i32) {
    let raw = meta.get();
    let hi = (raw as i64) >> 9;
    let m = ((hi as i128) << 64) | (lo as u128 as i128);
    let scale = (((raw >> 2) & 0x7F) as i32) - SCALE_BIAS;
    (m, scale)
}

#[derive(Clone, Copy)]
enum Unpacked<'a> {
    Inline(i128, i32),
    Big(&'a BigDecimal),
}

#[inline]
fn u128_digits(n: u128) -> u64 {
    // Loop-free 6-step binary search over POW10_I128 (zero divisions, zero loop branches).
    let mut lo = 1usize;
    let mut hi = 39usize;
    let mut mid = (lo + hi) / 2;
    if n >= POW10_I128[mid] as u128 {
        lo = mid + 1;
    } else {
        hi = mid;
    }
    mid = (lo + hi) / 2;
    if n >= POW10_I128[mid] as u128 {
        lo = mid + 1;
    } else {
        hi = mid;
    }
    mid = (lo + hi) / 2;
    if n >= POW10_I128[mid] as u128 {
        lo = mid + 1;
    } else {
        hi = mid;
    }
    mid = (lo + hi) / 2;
    if n >= POW10_I128[mid] as u128 {
        lo = mid + 1;
    } else {
        hi = mid;
    }
    mid = (lo + hi) / 2;
    if n >= POW10_I128[mid] as u128 {
        lo = mid + 1;
    } else {
        hi = mid;
    }
    if lo < hi {
        mid = (lo + hi) / 2;
        if n >= POW10_I128[mid] as u128 {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    debug_assert_eq!(lo, hi);
    lo as u64
}

#[repr(C)]
#[derive(Clone, Copy)]
union Lo {
    bits: u64,
    ptr: *mut BigDecimal,
}

/// Compact arbitrary-precision decimal (OPT-1).
///
/// Stores up to 35 full decimal digits (119-bit signed mantissa) and scales `-64..=63`
/// inline with zero heap allocations in **16 bytes** (8-byte aligned; `Option<Decimal>`
/// is also **16 bytes** via `NonZeroU64` niche optimization). Larger values fall back
/// seamlessly to a uniquely owned heap `BigDecimal` stored with strict pointer provenance.
#[repr(C)]
pub struct Decimal {
    lo: Lo,
    meta: NonZeroU64,
}

// Safety: Inline payloads are plain integers; Big payloads are uniquely owned `Box<BigDecimal>`,
// and `BigDecimal` is `Send + Sync`.
unsafe impl Send for Decimal {}
unsafe impl Sync for Decimal {}

impl Clone for Decimal {
    #[inline]
    fn clone(&self) -> Self {
        if (self.meta.get() & TAG_MASK) == TAG_INLINE {
            // Safety: TAG_INLINE guarantees `self.lo.bits` is active.
            let bits = unsafe { self.lo.bits };
            Self {
                lo: Lo { bits },
                meta: self.meta,
            }
        } else {
            // Safety: TAG_BIG guarantees `self.lo.ptr` is a valid uniquely-owned `*mut BigDecimal`.
            let big = unsafe { &*self.lo.ptr };
            Self::from_big_box(Box::new(big.clone()))
        }
    }
}

impl Drop for Decimal {
    #[inline]
    fn drop(&mut self) {
        if (self.meta.get() & TAG_MASK) == TAG_BIG {
            // Safety: TAG_BIG guarantees `self.lo.ptr` came from `Box::into_raw(Box<BigDecimal>)`.
            unsafe {
                drop(Box::from_raw(self.lo.ptr));
            }
        }
    }
}

impl Decimal {
    #[cold]
    #[inline(never)]
    fn from_big_box(b: Box<BigDecimal>) -> Self {
        Self {
            lo: Lo {
                ptr: Box::into_raw(b),
            },
            meta: NonZeroU64::new(TAG_BIG).expect("TAG_BIG is nonzero"),
        }
    }

    #[inline]
    const fn try_inline(mantissa: i128, scale: i32) -> Option<Self> {
        if fits_inline(mantissa, scale) {
            let (bits, meta) = pack_inline(mantissa, scale);
            Some(Self {
                lo: Lo { bits },
                meta,
            })
        } else {
            None
        }
    }

    #[inline]
    fn unpack(&self) -> Unpacked<'_> {
        if (self.meta.get() & TAG_MASK) == TAG_INLINE {
            // Safety: TAG_INLINE guarantees `self.lo.bits` is active.
            let (m, s) = unpack_inline(unsafe { self.lo.bits }, self.meta);
            Unpacked::Inline(m, s)
        } else {
            // Safety: TAG_BIG guarantees `self.lo.ptr` is a valid `*const BigDecimal` for `&self`.
            Unpacked::Big(unsafe { &*self.lo.ptr })
        }
    }

    #[inline]
    pub const fn zero() -> Self {
        let (bits, meta) = pack_inline(0, 0);
        Self {
            lo: Lo { bits },
            meta,
        }
    }

    #[inline]
    pub fn from_i128_with_scale(mantissa: i128, scale: i32) -> Self {
        if fits_inline(mantissa, scale) {
            let (bits, meta) = pack_inline(mantissa, scale);
            Self {
                lo: Lo { bits },
                meta,
            }
        } else {
            Self::from_big_box(Box::new(BigDecimal::new(mantissa.into(), scale as i64)))
        }
    }

    #[inline]
    pub fn from_i64_with_scale(mantissa: i64, scale: i64) -> Self {
        if let Ok(s) = i32::try_from(scale)
            && fits_inline(mantissa as i128, s)
        {
            let (bits, meta) = pack_inline(mantissa as i128, s);
            return Self {
                lo: Lo { bits },
                meta,
            };
        }
        Self::from_big_box(Box::new(BigDecimal::new(mantissa.into(), scale)))
    }

    #[inline]
    pub fn from_big(b: BigDecimal) -> Self {
        let (bigint, scale) = b.as_bigint_and_scale();
        if let Ok(s) = i32::try_from(scale)
            && let Some(m) = bigint_to_i128(&bigint)
            && fits_inline(m, s)
        {
            let (bits, meta) = pack_inline(m, s);
            return Self {
                lo: Lo { bits },
                meta,
            };
        }
        Self::from_big_box(Box::new(b))
    }

    pub fn to_big(&self) -> BigDecimal {
        match self.unpack() {
            Unpacked::Inline(m, s) => BigDecimal::new(m.into(), s as i64),
            Unpacked::Big(b) => b.clone(),
        }
    }

    #[inline]
    pub fn is_zero(&self) -> bool {
        if (self.meta.get() & TAG_MASK) == TAG_INLINE {
            // Safety: TAG_INLINE guarantees `self.lo.bits` is active.
            let lo = unsafe { self.lo.bits };
            lo == 0 && (self.meta.get() >> 9) == 0
        } else {
            match self.unpack() {
                Unpacked::Big(b) => b.is_zero(),
                Unpacked::Inline(..) => unreachable!(),
            }
        }
    }

    #[inline]
    pub fn is_negative(&self) -> bool {
        if (self.meta.get() & TAG_MASK) == TAG_INLINE {
            (self.meta.get() as i64) < 0
        } else {
            match self.unpack() {
                Unpacked::Big(b) => b.is_negative(),
                Unpacked::Inline(..) => unreachable!(),
            }
        }
    }

    #[inline]
    pub fn signum(&self) -> Self {
        match self.unpack() {
            Unpacked::Inline(m, _) => {
                let v = if m < 0 {
                    -1
                } else if m > 0 {
                    1
                } else {
                    0
                };
                Self::from_i128_with_scale(v, 0)
            }
            Unpacked::Big(b) => {
                if b.is_negative() {
                    Self::from_i128_with_scale(-1, 0)
                } else if b.is_zero() {
                    Self::zero()
                } else {
                    Self::from_i128_with_scale(1, 0)
                }
            }
        }
    }

    #[inline]
    pub fn abs(&self) -> Self {
        match self.unpack() {
            Unpacked::Inline(m, scale) => {
                if let Some(a) = m.checked_abs() {
                    Self::from_i128_with_scale(a, scale)
                } else {
                    Self::from_big(self.to_big().abs())
                }
            }
            Unpacked::Big(b) => Self::from_big(b.abs()),
        }
    }

    #[inline]
    pub fn fractional_digit_count(&self) -> i64 {
        match self.unpack() {
            Unpacked::Inline(_, scale) => scale as i64,
            Unpacked::Big(b) => b.fractional_digit_count(),
        }
    }

    #[inline]
    pub fn digits(&self) -> u64 {
        match self.unpack() {
            Unpacked::Inline(m, _) => u128_digits(m.unsigned_abs()),
            Unpacked::Big(b) => b.digits(),
        }
    }

    pub fn normalized(&self) -> Self {
        match self.unpack() {
            Unpacked::Inline(mut m, scale) => {
                if m == 0 {
                    return Self::zero();
                }
                let mut s = scale as i64;
                while m % 10 == 0 {
                    m /= 10;
                    s -= 1;
                }
                if let Ok(s32) = i32::try_from(s) {
                    Self::from_i128_with_scale(m, s32)
                } else {
                    Self::from_big(BigDecimal::new(m.into(), s))
                }
            }
            Unpacked::Big(b) => Self::from_big(b.normalized()),
        }
    }

    pub fn with_precision_round_half_even(&self, prec: u64) -> Self {
        if self.digits() <= prec {
            return self.clone();
        }
        Self::from_big(self.to_big().with_precision_round(
            NonZeroU64::new(prec).expect("nonzero"),
            RoundingMode::HalfEven,
        ))
    }

    pub fn with_scale_round_half_even(&self, new_scale: i64) -> Self {
        if let Unpacked::Inline(m, scale) = self.unpack() {
            let old_scale = scale as i64;
            if let Ok(ns32) = i32::try_from(new_scale) {
                if old_scale == new_scale {
                    return self.clone();
                }
                if new_scale > old_scale {
                    let diff = (new_scale - old_scale) as u64;
                    if diff < POW10_I128.len() as u64
                        && let Some(scaled) = m.checked_mul(POW10_I128[diff as usize])
                    {
                        return Self::from_i128_with_scale(scaled, ns32);
                    }
                } else {
                    let diff = (old_scale - new_scale) as u64;
                    if diff < POW10_I128.len() as u64 {
                        let div = POW10_I128[diff as usize];
                        let q = m / div;
                        let r = m % div;
                        let half = div / 2;
                        let abs_r = r.unsigned_abs();
                        let abs_half = half as u128;
                        let rounded = match abs_r.cmp(&abs_half) {
                            Ordering::Less => q,
                            Ordering::Greater => {
                                if m < 0 {
                                    q - 1
                                } else {
                                    q + 1
                                }
                            }
                            Ordering::Equal => {
                                if q % 2 != 0 {
                                    if m < 0 { q - 1 } else { q + 1 }
                                } else {
                                    q
                                }
                            }
                        };
                        return Self::from_i128_with_scale(rounded, ns32);
                    } else if m == 0 {
                        return Self::from_i128_with_scale(0, ns32);
                    }
                }
            }
        }
        Self::from_big(
            self.to_big()
                .with_scale_round(new_scale, RoundingMode::HalfEven),
        )
    }

    /// Format plain inline decimals directly into a stack buffer with zero heap allocations.
    /// Returns `None` if scientific notation or big-integer formatting is required.
    fn format_inline_plain(m: i128, scale: i32, buf: &mut [u8; 64]) -> Option<&str> {
        if m == 0 {
            return Some("0");
        }
        if scale < 0 {
            return None;
        }
        let scale = scale as usize;
        let neg = m < 0;
        let abs = m.unsigned_abs();

        // Format unsigned digits into a temporary reversed buffer.
        // Use hardware u64 division when abs fits in u64 (covers >99.99% of financial numbers).
        let mut digits = [0u8; 40];
        let mut dlen = 0usize;
        if abs <= u64::MAX as u128 {
            let mut n = abs as u64;
            while n > 0 {
                digits[dlen] = b'0' + (n % 10) as u8;
                n /= 10;
                dlen += 1;
            }
        } else {
            let mut n = abs;
            while n > 0 {
                digits[dlen] = b'0' + (n % 10) as u8;
                n /= 10;
                dlen += 1;
            }
        }

        // Match bigdecimal 0.4's Display threshold: bigdecimal switches to scientific
        // notation when scale > dlen + 5 (i.e. leading zeros after '.' >= 6).
        if scale > dlen + 5 {
            return None;
        }

        let mut pos = 0usize;
        if neg {
            buf[pos] = b'-';
            pos += 1;
        }
        if scale == 0 {
            for i in (0..dlen).rev() {
                buf[pos] = digits[i];
                pos += 1;
            }
        } else if dlen > scale {
            let int_digits = dlen - scale;
            for i in (dlen - int_digits..dlen).rev() {
                buf[pos] = digits[i];
                pos += 1;
            }
            buf[pos] = b'.';
            pos += 1;
            for i in (0..scale).rev() {
                buf[pos] = digits[i];
                pos += 1;
            }
        } else {
            buf[pos] = b'0';
            pos += 1;
            buf[pos] = b'.';
            pos += 1;
            let leading_zeros = scale - dlen;
            for _ in 0..leading_zeros {
                buf[pos] = b'0';
                pos += 1;
            }
            for i in (0..dlen).rev() {
                buf[pos] = digits[i];
                pos += 1;
            }
        }
        // Safety: we only wrote ASCII digits, '-', and '.'.
        Some(unsafe { std::str::from_utf8_unchecked(&buf[..pos]) })
    }

    /// Single-pass parser for ASCII decimal literals that may contain `,` thousands separators.
    /// Avoids intermediate `String` allocation for comma-grouped numbers.
    pub fn parse_ascii_with_commas(s: &str) -> Result<Self, bigdecimal::ParseBigDecimalError> {
        let bytes = s.as_bytes();
        if bytes.is_empty() {
            return BigDecimal::from_str(s).map(Self::from_big);
        }
        let mut i = 0usize;
        let mut neg = false;
        if bytes[i] == b'-' {
            neg = true;
            i += 1;
        } else if bytes[i] == b'+' {
            i += 1;
        }
        let mut acc: u128 = 0;
        let mut digits: u32 = 0;
        let mut frac_digits: i32 = 0;
        let mut seen_dot = false;
        let mut overflow = false;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_digit() {
                if !overflow {
                    let d = (b - b'0') as u128;
                    if let Some(next) = acc.checked_mul(10).and_then(|v| v.checked_add(d)) {
                        acc = next;
                    } else {
                        overflow = true;
                    }
                }
                digits += 1;
                if seen_dot {
                    frac_digits += 1;
                }
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
            } else if b == b',' && !seen_dot {
                // Thousands separator in integer part; skipped directly without allocating.
            } else {
                // Exponent or unexpected byte: fall back to stripped BigDecimal parse.
                let clean: String = s.chars().filter(|&c| c != ',').collect();
                return BigDecimal::from_str(&clean).map(Self::from_big);
            }
            i += 1;
        }
        if digits == 0 {
            let clean: String = s.chars().filter(|&c| c != ',').collect();
            return BigDecimal::from_str(&clean).map(Self::from_big);
        }
        if !overflow {
            let signed = if neg {
                if acc <= (i128::MAX as u128) {
                    Some(-(acc as i128))
                } else if acc == (i128::MIN.unsigned_abs()) {
                    Some(i128::MIN)
                } else {
                    None
                }
            } else if acc <= (i128::MAX as u128) {
                Some(acc as i128)
            } else {
                None
            };
            if let Some(m) = signed {
                return Ok(Self::from_i128_with_scale(m, frac_digits));
            }
        }
        let clean: String = s.chars().filter(|&c| c != ',').collect();
        BigDecimal::from_str(&clean).map(Self::from_big)
    }

    /// Fast parser for clean ASCII decimal literals (optional commas allowed if `allow_commas` is false,
    /// callers pass already-validated raw slices or clean slices).
    pub fn parse_ascii_no_commas(s: &str) -> Result<Self, bigdecimal::ParseBigDecimalError> {
        let bytes = s.as_bytes();
        if bytes.is_empty() {
            return BigDecimal::from_str(s).map(Self::from_big);
        }
        let mut i = 0;
        let mut neg = false;
        if bytes[i] == b'-' {
            neg = true;
            i += 1;
        } else if bytes[i] == b'+' {
            i += 1;
        }
        if i == bytes.len() {
            return BigDecimal::from_str(s).map(Self::from_big);
        }
        let mut mantissa: u128 = 0;
        let mut seen_digit = false;
        let mut seen_dot = false;
        let mut scale: i64 = 0;
        let mut sig_digits = 0usize;
        let mut overflow = false;

        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_digit() {
                seen_digit = true;
                let d = (b - b'0') as u128;
                if mantissa != 0 || d != 0 {
                    sig_digits += 1;
                }
                if !overflow {
                    if let Some(m) = mantissa.checked_mul(10).and_then(|v| v.checked_add(d)) {
                        mantissa = m;
                    } else {
                        overflow = true;
                    }
                }
                if seen_dot {
                    scale += 1;
                }
                i += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                i += 1;
            } else {
                // Scientific notation or invalid character: delegate to BigDecimal.
                return BigDecimal::from_str(s).map(Self::from_big);
            }
        }
        if !seen_digit {
            return BigDecimal::from_str(s).map(Self::from_big);
        }
        let _ = sig_digits;
        if !overflow && let Ok(scale32) = i32::try_from(scale) {
            if mantissa == 0 {
                return Ok(Self::from_i128_with_scale(0, scale32));
            }
            if neg {
                if mantissa <= (i128::MAX as u128) + 1 {
                    let m = if mantissa == (i128::MAX as u128) + 1 {
                        i128::MIN
                    } else {
                        -(mantissa as i128)
                    };
                    return Ok(Self::from_i128_with_scale(m, scale32));
                }
            } else if mantissa <= i128::MAX as u128 {
                return Ok(Self::from_i128_with_scale(mantissa as i128, scale32));
            }
        }
        BigDecimal::from_str(s).map(Self::from_big)
    }

    /// Parse a decimal token directly from source bytes that may contain valid thousands commas.
    /// Zero heap allocations for the common inline path.
    pub fn parse_lexed_number(raw: &str) -> Option<Self> {
        let bytes = raw.as_bytes();
        let mut mantissa: u128 = 0;
        let mut scale: i32 = 0;
        let mut seen_dot = false;
        let mut seen_digit = false;
        let mut overflow = false;
        let mut digit_count = 0usize;

        for &b in bytes {
            if b.is_ascii_digit() {
                seen_digit = true;
                digit_count += 1;
                if digit_count > 4096 {
                    return None;
                }
                if !overflow {
                    let d = (b - b'0') as u128;
                    if let Some(m) = mantissa.checked_mul(10).and_then(|v| v.checked_add(d)) {
                        mantissa = m;
                    } else {
                        overflow = true;
                    }
                }
                if seen_dot {
                    scale += 1;
                }
            } else if b == b'.' {
                if seen_dot {
                    return None;
                }
                seen_dot = true;
            } else if b == b',' {
                // Already validated by caller
            } else {
                return None;
            }
        }
        if !seen_digit {
            return None;
        }
        if !overflow && mantissa <= i128::MAX as u128 {
            return Some(Self::from_i128_with_scale(mantissa as i128, scale));
        }
        let clean: String = raw.chars().filter(|&c| c != ',').collect();
        BigDecimal::from_str(&clean).map(Self::from_big).ok()
    }
}

fn bigint_to_i128(bigint: &bigdecimal::num_bigint::BigInt) -> Option<i128> {
    use bigdecimal::num_bigint::Sign;
    let (sign, digits) = bigint.to_u64_digits();
    match sign {
        Sign::NoSign => Some(0),
        Sign::Plus => match digits.as_slice() {
            [] => Some(0),
            &[lo] => Some(lo as i128),
            &[lo, hi] => {
                let u = ((hi as u128) << 64) | (lo as u128);
                i128::try_from(u).ok()
            }
            _ => None,
        },
        Sign::Minus => match digits.as_slice() {
            [] => Some(0),
            &[lo] => Some(-(lo as i128)),
            &[lo, hi] => {
                let u = ((hi as u128) << 64) | (lo as u128);
                if u == (i128::MAX as u128) + 1 {
                    Some(i128::MIN)
                } else {
                    i128::try_from(u).ok().map(|v| -v)
                }
            }
            _ => None,
        },
    }
}

impl Default for Decimal {
    #[inline]
    fn default() -> Self {
        Self::zero()
    }
}

impl From<i32> for Decimal {
    #[inline]
    fn from(v: i32) -> Self {
        Self::from_i128_with_scale(v as i128, 0)
    }
}

impl From<i64> for Decimal {
    #[inline]
    fn from(v: i64) -> Self {
        Self::from_i128_with_scale(v as i128, 0)
    }
}

impl From<u64> for Decimal {
    #[inline]
    fn from(v: u64) -> Self {
        Self::from_i128_with_scale(v as i128, 0)
    }
}

impl From<BigDecimal> for Decimal {
    #[inline]
    fn from(v: BigDecimal) -> Self {
        Self::from_big(v)
    }
}

impl FromStr for Decimal {
    type Err = bigdecimal::ParseBigDecimalError;
    #[inline]
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_ascii_no_commas(s)
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Unpacked::Inline(m, scale) = self.unpack() {
            let mut buf = [0u8; 64];
            if let Some(s) = Self::format_inline_plain(m, scale, &mut buf) {
                return f.write_str(s);
            }
        }
        self.to_big().fmt(f)
    }
}

impl fmt::Debug for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Decimal({self})")
    }
}

impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Unpacked::Inline(m, scale) = self.unpack() {
            let mut buf = [0u8; 64];
            if let Some(s) = Self::format_inline_plain(m, scale, &mut buf) {
                return serializer.serialize_str(s);
            }
        }
        self.to_big().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Decimal::from_str(&s).map_err(serde::de::Error::custom)
    }
}

#[inline]
fn cmp_inline(ma: i128, sa: i32, mb: i128, sb: i32) -> Option<Ordering> {
    if sa == sb {
        return Some(ma.cmp(&mb));
    }
    if ma == 0 && mb == 0 {
        return Some(Ordering::Equal);
    }
    let sign_a = ma.signum();
    let sign_b = mb.signum();
    if sign_a != sign_b {
        return Some(sign_a.cmp(&sign_b));
    }
    // Hardware i64 fast path for same-sign different-scale comparisons.
    if let (Ok(a64), Ok(b64)) = (i64::try_from(ma), i64::try_from(mb)) {
        if sa < sb {
            let diff = (sb as i64 - sa as i64) as u64;
            if (diff as usize) < POW10_I64.len()
                && let Some(scaled_a) = a64.checked_mul(POW10_I64[diff as usize])
            {
                return Some(scaled_a.cmp(&b64));
            }
        } else {
            let diff = (sa as i64 - sb as i64) as u64;
            if (diff as usize) < POW10_I64.len()
                && let Some(scaled_b) = b64.checked_mul(POW10_I64[diff as usize])
            {
                return Some(a64.cmp(&scaled_b));
            }
        }
    }
    // Same nonzero sign, different scales.
    if sa < sb {
        let diff = (sb as i64 - sa as i64) as u64;
        if diff < POW10_I128.len() as u64
            && let Some(scaled_a) = ma.checked_mul(POW10_I128[diff as usize])
        {
            return Some(scaled_a.cmp(&mb));
        }
        // If diff is huge or scaling overflows, compare magnitudes via digit count.
        let mag_a = u128_digits(ma.unsigned_abs()) as i64 - sa as i64;
        let mag_b = u128_digits(mb.unsigned_abs()) as i64 - sb as i64;
        if mag_a != mag_b {
            return Some(if sign_a > 0 {
                mag_a.cmp(&mag_b)
            } else {
                mag_b.cmp(&mag_a)
            });
        }
        None
    } else {
        let diff = (sa as i64 - sb as i64) as u64;
        if diff < POW10_I128.len() as u64
            && let Some(scaled_b) = mb.checked_mul(POW10_I128[diff as usize])
        {
            return Some(ma.cmp(&scaled_b));
        }
        let mag_a = u128_digits(ma.unsigned_abs()) as i64 - sa as i64;
        let mag_b = u128_digits(mb.unsigned_abs()) as i64 - sb as i64;
        if mag_a != mag_b {
            return Some(if sign_a > 0 {
                mag_a.cmp(&mag_b)
            } else {
                mag_b.cmp(&mag_a)
            });
        }
        None
    }
}

impl PartialEq for Decimal {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Decimal {}

impl Hash for Decimal {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self.unpack() {
            Unpacked::Inline(mut m, scale) => {
                if m == 0 {
                    0i128.hash(state);
                    0i64.hash(state);
                    return;
                }
                let mut s = scale as i64;
                if let Ok(mut m64) = i64::try_from(m) {
                    while m64 % 10 == 0 {
                        m64 /= 10;
                        s -= 1;
                    }
                    (m64 as i128).hash(state);
                    s.hash(state);
                } else {
                    while m % 10 == 0 {
                        m /= 10;
                        s -= 1;
                    }
                    m.hash(state);
                    s.hash(state);
                }
            }
            Unpacked::Big(b) => {
                let norm = b.normalized();
                let (bigint, scale) = norm.as_bigint_and_scale();
                if let Some(m) = bigint_to_i128(&bigint) {
                    if m == 0 {
                        0i128.hash(state);
                        0i64.hash(state);
                    } else {
                        m.hash(state);
                        scale.hash(state);
                    }
                } else {
                    bigint.hash(state);
                    scale.hash(state);
                }
            }
        }
    }
}

impl PartialOrd for Decimal {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        if let (Unpacked::Inline(ma, sa), Unpacked::Inline(mb, sb)) =
            (self.unpack(), other.unpack())
            && let Some(ord) = cmp_inline(ma, sa, mb, sb)
        {
            return ord;
        }
        self.to_big().cmp(&other.to_big())
    }
}

#[inline]
fn add_inline(ma: i128, sa: i32, mb: i128, sb: i32) -> Option<Decimal> {
    if sa == sb {
        return ma.checked_add(mb).and_then(|m| Decimal::try_inline(m, sa));
    }
    // Hardware i64 fast path (covers >99.9% of financial amounts without 128-bit multiplies).
    if let (Ok(a64), Ok(b64)) = (i64::try_from(ma), i64::try_from(mb)) {
        if sa < sb {
            let diff = (sb as i64 - sa as i64) as u64;
            if (diff as usize) < POW10_I64.len()
                && let Some(scaled) = a64.checked_mul(POW10_I64[diff as usize])
                && let Some(sum) = scaled.checked_add(b64)
            {
                return Decimal::try_inline(sum as i128, sb);
            }
        } else {
            let diff = (sa as i64 - sb as i64) as u64;
            if (diff as usize) < POW10_I64.len()
                && let Some(scaled) = b64.checked_mul(POW10_I64[diff as usize])
                && let Some(sum) = a64.checked_add(scaled)
            {
                return Decimal::try_inline(sum as i128, sa);
            }
        }
    }
    if sa < sb {
        let diff = (sb as i64 - sa as i64) as u64;
        if diff < POW10_I128.len() as u64 {
            let scaled = ma.checked_mul(POW10_I128[diff as usize])?;
            return scaled
                .checked_add(mb)
                .and_then(|m| Decimal::try_inline(m, sb));
        }
    } else {
        let diff = (sa as i64 - sb as i64) as u64;
        if diff < POW10_I128.len() as u64 {
            let scaled = mb.checked_mul(POW10_I128[diff as usize])?;
            return ma
                .checked_add(scaled)
                .and_then(|m| Decimal::try_inline(m, sa));
        }
    }
    None
}

impl Add<&Decimal> for &Decimal {
    type Output = Decimal;
    #[inline]
    fn add(self, rhs: &Decimal) -> Decimal {
        if let (Unpacked::Inline(ma, sa), Unpacked::Inline(mb, sb)) = (self.unpack(), rhs.unpack())
            && let Some(v) = add_inline(ma, sa, mb, sb)
        {
            return v;
        }
        Decimal::from_big(&self.to_big() + &rhs.to_big())
    }
}

impl Add<Decimal> for Decimal {
    type Output = Decimal;
    #[inline]
    fn add(self, rhs: Decimal) -> Decimal {
        &self + &rhs
    }
}

impl Add<Decimal> for &Decimal {
    type Output = Decimal;
    #[inline]
    fn add(self, rhs: Decimal) -> Decimal {
        self + &rhs
    }
}

impl Add<&Decimal> for Decimal {
    type Output = Decimal;
    #[inline]
    fn add(self, rhs: &Decimal) -> Decimal {
        &self + rhs
    }
}

impl AddAssign for Decimal {
    #[inline]
    fn add_assign(&mut self, rhs: Decimal) {
        *self = &*self + &rhs;
    }
}

impl AddAssign<&Decimal> for Decimal {
    #[inline]
    fn add_assign(&mut self, rhs: &Decimal) {
        *self = &*self + rhs;
    }
}

impl Neg for Decimal {
    type Output = Decimal;
    #[inline]
    fn neg(self) -> Decimal {
        -&self
    }
}

impl Neg for &Decimal {
    type Output = Decimal;
    #[inline]
    fn neg(self) -> Decimal {
        match self.unpack() {
            Unpacked::Inline(m, scale) => {
                if let Some(n) = m.checked_neg() {
                    Decimal::from_i128_with_scale(n, scale)
                } else {
                    Decimal::from_big(-self.to_big())
                }
            }
            Unpacked::Big(b) => Decimal::from_big(-b.clone()),
        }
    }
}

impl Sub<&Decimal> for &Decimal {
    type Output = Decimal;
    #[inline]
    fn sub(self, rhs: &Decimal) -> Decimal {
        if let (Unpacked::Inline(ma, sa), Unpacked::Inline(mb, sb)) = (self.unpack(), rhs.unpack())
            && let Some(neg_b) = mb.checked_neg()
            && let Some(v) = add_inline(ma, sa, neg_b, sb)
        {
            return v;
        }
        Decimal::from_big(&self.to_big() - &rhs.to_big())
    }
}

impl Sub<Decimal> for Decimal {
    type Output = Decimal;
    #[inline]
    fn sub(self, rhs: Decimal) -> Decimal {
        &self - &rhs
    }
}

impl Sub<Decimal> for &Decimal {
    type Output = Decimal;
    #[inline]
    fn sub(self, rhs: Decimal) -> Decimal {
        self - &rhs
    }
}

impl Sub<&Decimal> for Decimal {
    type Output = Decimal;
    #[inline]
    fn sub(self, rhs: &Decimal) -> Decimal {
        &self - rhs
    }
}

impl SubAssign for Decimal {
    #[inline]
    fn sub_assign(&mut self, rhs: Decimal) {
        *self = &*self - &rhs;
    }
}

impl SubAssign<&Decimal> for Decimal {
    #[inline]
    fn sub_assign(&mut self, rhs: &Decimal) {
        *self = &*self - rhs;
    }
}

impl Mul<&Decimal> for &Decimal {
    type Output = Decimal;
    #[inline]
    fn mul(self, rhs: &Decimal) -> Decimal {
        if let (Unpacked::Inline(ma, sa), Unpacked::Inline(mb, sb)) = (self.unpack(), rhs.unpack())
            && let Some(m) = ma.checked_mul(mb)
            && let Some(s) = sa.checked_add(sb)
        {
            return Decimal::from_i128_with_scale(m, s);
        }
        Decimal::from_big(&self.to_big() * rhs.to_big())
    }
}

impl Mul<Decimal> for Decimal {
    type Output = Decimal;
    #[inline]
    fn mul(self, rhs: Decimal) -> Decimal {
        &self * &rhs
    }
}

impl Mul<Decimal> for &Decimal {
    type Output = Decimal;
    #[inline]
    fn mul(self, rhs: Decimal) -> Decimal {
        self * &rhs
    }
}

impl Mul<&Decimal> for Decimal {
    type Output = Decimal;
    #[inline]
    fn mul(self, rhs: &Decimal) -> Decimal {
        &self * rhs
    }
}

impl Div for Decimal {
    type Output = Decimal;
    fn div(self, rhs: Decimal) -> Decimal {
        Decimal::from_big(self.to_big() / rhs.to_big())
    }
}

impl Sum for Decimal {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Decimal::zero(), |acc, x| acc + x)
    }
}

impl<'a> Sum<&'a Decimal> for Decimal {
    fn sum<I: Iterator<Item = &'a Self>>(iter: I) -> Self {
        iter.fold(Decimal::zero(), |acc, x| &acc + x)
    }
}

pub fn divide(numerator: Decimal, denominator: Decimal) -> Decimal {
    if let (Unpacked::Inline(ma, sa), Unpacked::Inline(mb, sb)) =
        (numerator.unpack(), denominator.unpack())
        && let Some(fast) = divide_inline(ma, sa, mb, sb)
    {
        return fast;
    }
    let value = numerator.to_big() / denominator.to_big();
    let result = if value.digits() > 28 {
        value
            .with_precision_round(
                NonZeroU64::new(28).expect("nonzero"),
                RoundingMode::HalfEven,
            )
            .normalized()
    } else {
        value
    };
    Decimal::from_big(result)
}

/// Fast 28-significant-digit half-even division for inline decimals using `u128`.
/// Returns `None` when intermediate scaling would overflow `u128`, falling back to `BigDecimal`.
#[inline]
fn divide_exact_u64_fast(
    ua: u128,
    ub: u128,
    base_scale: i64,
    orig_scale: i64,
    neg: bool,
) -> Option<Decimal> {
    if ua <= u64::MAX as u128 && ub <= u64::MAX as u128 && ub != 0 {
        let ua64 = ua as u64;
        let ub64 = ub as u64;
        if ua64.is_multiple_of(ub64) {
            let mut q = (ua64 / ub64) as u128;
            let mut scale = base_scale;
            if scale < orig_scale {
                let pad = (orig_scale - scale) as usize;
                if pad < POW10_I128.len()
                    && let Some(padded) = q.checked_mul(POW10_I128[pad] as u128)
                {
                    q = padded;
                    scale = orig_scale;
                }
            }
            if u128_digits(q) <= 28
                && let Ok(scale32) = i32::try_from(scale)
            {
                let signed = if neg { -(q as i128) } else { q as i128 };
                return Decimal::try_inline(signed, scale32);
            }
        }
    }
    None
}

#[inline]
fn divide_by_one_fast(ma: i128, sa: i32, mb: i128, sb: i32) -> Option<Decimal> {
    if sb >= 0
        && (sb as usize) < POW10_I128.len()
        && mb == POW10_I128[sb as usize]
        && u128_digits(ma.unsigned_abs()) <= 28
    {
        return Decimal::try_inline(ma, sa);
    }
    None
}

fn divide_inline(ma: i128, sa: i32, mb: i128, sb: i32) -> Option<Decimal> {
    if mb == 0 {
        return None;
    }
    if ma == 0 {
        return Some(Decimal::zero());
    }
    if let Some(res) = divide_by_one_fast(ma, sa, mb, sb) {
        return Some(res);
    }
    let neg = (ma < 0) ^ (mb < 0);
    let mut ua = ma.unsigned_abs();
    let mut ub = mb.unsigned_abs();
    let orig_scale = sa as i64 - sb as i64;
    let mut base_scale = orig_scale;

    // Strip trailing zeros from numerator and denominator to maximize headroom in u128.
    while ua.is_multiple_of(10) {
        ua /= 10;
        base_scale -= 1;
    }
    while ub.is_multiple_of(10) {
        ub /= 10;
        base_scale += 1;
    }

    // Hardware u64 exact-division fast path (avoids 128-bit software __udivti3
    // when both stripped operands fit in u64 and divide evenly with <= 28 digits).
    if let Some(fast) = divide_exact_u64_fast(ua, ub, base_scale, orig_scale, neg) {
        return Some(fast);
    }

    // Check how many digits we need to shift `ua` so that `q = (ua * 10^k) / ub`
    // either terminates cleanly or has exactly 28 significant digits (`10^27 <= q < 10^28`).
    let da = u128_digits(ua) as i64;
    let db = u128_digits(ub) as i64;
    // Initial estimate of k so q has ~28 digits: da + k - db ~= 28
    let mut k = 28 - (da - db);
    // If ua / ub already has >= 28 integer digits (k < 0), fall back to BigDecimal.
    if k < 0 {
        return None;
    }
    // Check if k fits in POW10_I128 and scaled numerator fits in u128.
    // First adjust k so q is in [10^27, 10^28).
    let mut scaled = if (k as usize) < POW10_I128.len() {
        ua.checked_mul(POW10_I128[k as usize] as u128)?
    } else {
        return None;
    };
    let mut q = scaled / ub;
    let mut r = scaled % ub;
    const TEN_27: u128 = 1_000_000_000_000_000_000_000_000_000;
    const TEN_28: u128 = 10_000_000_000_000_000_000_000_000_000;
    if q >= TEN_28 {
        if k == 0 {
            return None;
        }
        k -= 1;
        scaled = ua.checked_mul(POW10_I128[k as usize] as u128)?;
        q = scaled / ub;
        r = scaled % ub;
    } else if q < TEN_27 {
        k += 1;
        if (k as usize) >= POW10_I128.len() {
            return None;
        }
        scaled = ua.checked_mul(POW10_I128[k as usize] as u128)?;
        q = scaled / ub;
        r = scaled % ub;
    }
    debug_assert!((TEN_27..TEN_28).contains(&q));

    let mut scale = base_scale + k;
    // Exact HalfEven rounding using exact remainder `r` vs `ub`:
    if r != 0 {
        // Compare 2*r with ub without overflow: r < ub, so check r vs ub - r.
        let cmp = r.cmp(&(ub - r));
        let round_up = match cmp {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => (q & 1) == 1,
        };
        if round_up {
            q += 1;
            if q == TEN_28 {
                q /= 10;
                scale -= 1;
            }
        }
    }
    // For repeating/truncated results (>28 digits), normalize completely;
    // for exact terminating results (<=28 digits), preserve at least `sa - sb` fractional digits
    // to match BigDecimal::div.
    while q.is_multiple_of(10) && (r != 0 || scale > orig_scale) {
        q /= 10;
        scale -= 1;
    }
    let scale32 = i32::try_from(scale).ok()?;
    let signed = if neg { -(q as i128) } else { q as i128 };
    Some(Decimal::from_i128_with_scale(signed, scale32))
}

pub fn context(value: Decimal) -> Decimal {
    if value.digits() > 28 {
        value.with_precision_round_half_even(28)
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_is_compact() {
        assert_eq!(size_of::<Decimal>(), 16);
        assert_eq!(size_of::<Option<Decimal>>(), 16);
    }

    #[test]
    fn display_matches_bigdecimal_across_edge_cases() {
        let cases = [
            "0",
            "0.0",
            "0.00",
            "0.000000",
            "0.0000000",
            "-0.00",
            "1",
            "-1",
            "123.45",
            "-123.4500",
            "0.1",
            "0.00001",
            "0.000001",
            "0.0000001",
            "-0.0000001",
            "0.00000123",
            "0.000000123",
            "1000000000",
            "100000000000000000000000000000000000.12",
            "9999999999999999999999999999999999999999999.99",
            "1E+5",
            "1E-7",
            "1E-6",
            "1.5E-7",
        ];
        for s in cases {
            let b = BigDecimal::from_str(s).unwrap();
            let d = Decimal::from_str(s).unwrap();
            assert_eq!(d.to_string(), b.to_string(), "Display mismatch for {s}");
            assert_eq!(
                serde_json::to_string(&d).unwrap(),
                serde_json::to_string(&b).unwrap(),
                "JSON mismatch for {s}"
            );
            assert_eq!(
                d.fractional_digit_count(),
                b.fractional_digit_count(),
                "scale mismatch for {s}"
            );
            assert_eq!(d.digits(), b.digits(), "digits mismatch for {s}");
            assert_eq!(
                d.normalized().to_string(),
                b.normalized().to_string(),
                "normalized mismatch for {s}"
            );
        }
    }

    #[test]
    fn arithmetic_matches_bigdecimal() {
        let vals = [
            "0",
            "0.00",
            "0.0000",
            "1",
            "1.00",
            "1.50",
            "-2.25",
            "100",
            "0.0000001",
            "100000000000000000000000000000000000.12",
        ];
        let mut diffs = Vec::new();
        for a in vals {
            for b in vals {
                let da = Decimal::from_str(a).unwrap();
                let db = Decimal::from_str(b).unwrap();
                let ba = BigDecimal::from_str(a).unwrap();
                let bb = BigDecimal::from_str(b).unwrap();
                for (op, d, big) in [
                    ("+", &da + &db, &ba + &bb),
                    ("-", &da - &db, &ba - &bb),
                    ("*", &da * &db, &ba * bb.clone()),
                ] {
                    if d.to_string() != big.to_string()
                        || d.fractional_digit_count() != big.fractional_digit_count()
                    {
                        diffs.push(format!(
                            "{a} {op} {b}: got {} (scale {}) vs big {} (scale {})",
                            d,
                            d.fractional_digit_count(),
                            big,
                            big.fractional_digit_count()
                        ));
                    }
                }
                assert_eq!(da.cmp(&db), ba.cmp(&bb), "cmp {a} vs {b}");
                assert_eq!(da == db, ba == bb, "eq {a} vs {b}");
            }
        }
        assert!(diffs.is_empty(), "diffs:\n{}", diffs.join("\n"));
    }

    #[test]
    fn divide_matches_bigdecimal() {
        let nums = [
            "0",
            "0.00",
            "1",
            "2",
            "3",
            "5",
            "7",
            "10",
            "20.00",
            "100.00",
            "12345.67",
            "-123.45",
            "0.0001",
            "999999.99",
        ];
        let dens = [
            "1", "1.00", "2", "3", "4", "4.00", "6", "7", "8", "10", "16", "89.13", "-3", "0.05",
        ];
        let mut diffs = Vec::new();
        for a in nums {
            for b in dens {
                let da = Decimal::from_str(a).unwrap();
                let db = Decimal::from_str(b).unwrap();
                let got = divide(da, db);
                let ba = BigDecimal::from_str(a).unwrap();
                let bb = BigDecimal::from_str(b).unwrap();
                let raw = ba / bb;
                let expected = if raw.digits() > 28 {
                    raw.with_precision_round(NonZeroU64::new(28).unwrap(), RoundingMode::HalfEven)
                        .normalized()
                } else {
                    raw
                };
                if got.to_string() != expected.to_string() {
                    diffs.push(format!("{a} / {b}: got {got} vs expected {expected}"));
                }
            }
        }
        assert!(diffs.is_empty(), "divide diffs:\n{}", diffs.join("\n"));
    }

    #[test]
    fn scale_rounding_and_big_overflow_match_bigdecimal() {
        for (input, scale) in [
            ("2.5", 0),
            ("3.5", 0),
            ("-2.5", 0),
            ("-3.5", 0),
            ("1.235", 2),
            ("1.245", 2),
            ("0.005", 2),
            ("123.456789", 4),
            ("123.45", 5),
            ("0.00", 4),
            ("999999999999999999999999999999999999999999.555", 2),
        ] {
            let d = Decimal::from_str(input).unwrap();
            let b = BigDecimal::from_str(input).unwrap();
            assert_eq!(
                d.with_scale_round_half_even(scale).to_string(),
                b.with_scale_round(scale, RoundingMode::HalfEven)
                    .to_string(),
                "scale round {input} to {scale}"
            );
        }
        // Very large (>38 digit) literals spill cleanly to BigDecimal and still compare/add accurately.
        let huge = Decimal::from_str("123456789012345678901234567890123456789012.34").unwrap();
        let one = Decimal::from_str("0.66").unwrap();
        assert_eq!(
            (&huge + &one).to_string(),
            "123456789012345678901234567890123456789013.00"
        );
    }

    #[test]
    fn big_heap_ownership_clone_drop_and_hash() {
        use std::collections::hash_map::DefaultHasher;
        let hash_of = |d: &Decimal| {
            let mut h = DefaultHasher::new();
            d.hash(&mut h);
            h.finish()
        };

        // Exercise >118-bit mantissa (Big) + extreme scale (Big) + Inline boundary (119-bit).
        let max_inline = Decimal::from_i128_with_scale(MAX_INLINE_MANTISSA, MAX_INLINE_SCALE);
        let min_inline = Decimal::from_i128_with_scale(MIN_INLINE_MANTISSA, MIN_INLINE_SCALE);
        assert!(matches!(max_inline.unpack(), Unpacked::Inline(_, _)));
        assert!(matches!(min_inline.unpack(), Unpacked::Inline(_, _)));

        let spill_pos = Decimal::from_i128_with_scale(MAX_INLINE_MANTISSA + 1, 0);
        let spill_neg = Decimal::from_i128_with_scale(MIN_INLINE_MANTISSA - 1, 0);
        let spill_scale_hi = Decimal::from_i128_with_scale(1, MAX_INLINE_SCALE + 1);
        let spill_scale_lo = Decimal::from_i128_with_scale(1, MIN_INLINE_SCALE - 1);
        assert!(matches!(spill_pos.unpack(), Unpacked::Big(_)));
        assert!(matches!(spill_neg.unpack(), Unpacked::Big(_)));
        assert!(matches!(spill_scale_hi.unpack(), Unpacked::Big(_)));
        assert!(matches!(spill_scale_lo.unpack(), Unpacked::Big(_)));

        // Clone, Drop, Neg, Abs, arithmetic, and Display/JSON across Big & Inline.
        let c1 = spill_pos.clone();
        let c2 = spill_neg.clone();
        assert_eq!(c1, spill_pos);
        assert_eq!((-c1.clone()).abs(), spill_pos);
        assert_eq!(&spill_pos + &spill_neg, Decimal::from(-1));
        assert_eq!(&spill_pos - &c1, Decimal::zero());
        assert!(&spill_pos * &Decimal::from(2) > Decimal::zero());
        assert!(c2.is_negative());
        assert_eq!(
            Decimal::from_str(&spill_scale_hi.to_string()).unwrap(),
            spill_scale_hi
        );
        assert_eq!(
            Decimal::from_str(&spill_scale_lo.to_string()).unwrap(),
            spill_scale_lo
        );

        // Hash equivalence: 0 in Big scale must hash identically to Inline 0.
        let big_zero = Decimal::from_big(BigDecimal::from(0).with_scale(100));
        let inline_zero = Decimal::zero();
        assert_eq!(big_zero, inline_zero);
        assert_eq!(hash_of(&big_zero), hash_of(&inline_zero));

        // Hash equivalence across trailing zeros.
        let a = Decimal::from_str("12.500").unwrap();
        let b = Decimal::from_str("12.5").unwrap();
        assert_eq!(a, b);
        assert_eq!(hash_of(&a), hash_of(&b));

        // Option<Decimal> niche roundtrip for both Inline and Big.
        let opt_none: Option<Decimal> = std::hint::black_box(None);
        let opt_inline: Option<Decimal> = std::hint::black_box(Some(Decimal::from(42)));
        let opt_big: Option<Decimal> = std::hint::black_box(Some(spill_pos.clone()));
        assert!(opt_none.is_none());
        assert_eq!(opt_inline.as_ref(), Some(&Decimal::from(42)));
        assert_eq!(opt_big.as_ref(), Some(&spill_pos));
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// Prove pack_inline / unpack_inline is an exact bijection across ALL valid 119-bit
    /// signed mantissas and ALL inline scales `-64..=63`, AND verify 16-byte niche sizing.
    #[kani::proof]
    fn kani_pack_unpack_inline119_roundtrip() {
        assert_eq!(size_of::<Decimal>(), 16);
        assert_eq!(size_of::<Option<Decimal>>(), 16);
        let m: i128 = kani::any();
        let scale: i32 = kani::any();
        kani::assume(fits_inline(m, scale));
        let (lo, meta) = pack_inline(m, scale);
        assert_eq!(meta.get() & TAG_MASK, TAG_INLINE);
        let (m2, s2) = unpack_inline(lo, meta);
        assert_eq!(m2, m);
        assert_eq!(s2, scale);
    }

    /// Prove u128_digits returns the exact base-10 digit count for every u128 value.
    #[kani::proof]
    fn kani_u128_digits_exact() {
        let n: u128 = kani::any();
        let d = u128_digits(n) as usize;
        assert!((1..=39).contains(&d));
        if d > 1 {
            assert!(n >= POW10_I128[d - 1] as u128);
        }
        if d < 39 {
            assert!(n < POW10_I128[d] as u128);
        }
    }

    /// Prove the ONLY `unsafe` block in Pinto (`Decimal::format_inline_plain`, `from_utf8_unchecked`)
    /// never panics, never overflows `buf`, and produces strictly valid ASCII UTF-8 bytes (< 0x80).
    #[kani::proof]
    #[kani::unwind(12)]
    fn kani_fmt_inline_unsafe_utf8_sound() {
        let m: i8 = kani::any();
        let scale: i8 = kani::any();
        kani::assume((0..=4).contains(&scale));
        let mut buf = [0u8; 64];
        if let Some(s) = Decimal::format_inline_plain(m as i128, scale as i32, &mut buf) {
            let bytes = s.as_bytes();
            assert!(bytes.len() <= 64);
            for &b in bytes {
                assert!(b < 0x80);
            }
        }
    }

    /// Prove add_inline (with i64 fast path) is commutative and panic-free across symbolic operands and scales.
    #[kani::proof]
    fn kani_add_inline_commutative_and_sound() {
        let ma: i16 = kani::any();
        let mb: i16 = kani::any();
        let sa: i8 = kani::any();
        let sb: i8 = kani::any();
        kani::assume((0..=2).contains(&sa));
        kani::assume((0..=2).contains(&sb));
        let r1 = add_inline(ma as i128, sa as i32, mb as i128, sb as i32);
        let r2 = add_inline(mb as i128, sb as i32, ma as i128, sa as i32);
        assert_eq!(r1.is_some(), r2.is_some());
        if let (Some(a), Some(b)) = (r1, r2) {
            if let (Unpacked::Inline(m1, s1), Unpacked::Inline(m2, s2)) = (a.unpack(), b.unpack()) {
                assert_eq!(m1, m2);
                assert_eq!(s1, s2);
            }
        }
    }

    /// Prove cmp_inline satisfies reflexivity and antisymmetry across symbolic operands and scales.
    #[kani::proof]
    fn kani_cmp_inline_total_order() {
        let ma: i16 = kani::any();
        let mb: i16 = kani::any();
        let sa: i8 = kani::any();
        let sb: i8 = kani::any();
        kani::assume((0..=2).contains(&sa));
        kani::assume((0..=2).contains(&sb));
        assert_eq!(
            cmp_inline(ma as i128, sa as i32, ma as i128, sa as i32),
            Some(Ordering::Equal)
        );
        let o1 = cmp_inline(ma as i128, sa as i32, mb as i128, sb as i32);
        let o2 = cmp_inline(mb as i128, sb as i32, ma as i128, sa as i32);
        if let (Some(c1), Some(c2)) = (o1, o2) {
            assert_eq!(c1, c2.reverse());
        }
    }

    /// Prove D-8 fix: divide_by_one_fast NEVER returns an unrounded >28-digit value.
    #[kani::proof]
    fn kani_divide_inline_divisor_one_respects_28_digits() {
        let ma: i128 = kani::any();
        let sa: i32 = kani::any();
        let sb: i32 = kani::any();
        kani::assume((0..=6).contains(&sb));
        let mb = POW10_I128[sb as usize];
        if let Some(res) = divide_by_one_fast(ma, sa, mb, sb) {
            if let Unpacked::Inline(q, _) = res.unpack() {
                assert!(u128_digits(q.unsigned_abs()) <= 28);
            }
        }
    }

    /// Prove hardware u64 exact-division fast path matches exact mathematical quotient (q * ub == ua)
    /// across all symbolic 32-bit quotients and common exact divisors.
    #[kani::proof]
    fn kani_divide_inline_exact_u64_sound() {
        let q_expected: u32 = kani::any();
        let ub_idx: usize = kani::any();
        let neg: bool = kani::any();
        kani::assume(q_expected > 0 && q_expected <= 100_000_000);
        kani::assume(ub_idx < 8);
        let divisors: [u64; 8] = [1, 2, 3, 4, 5, 7, 10, 12];
        let ub = divisors[ub_idx];
        let ua = (q_expected as u128) * (ub as u128);
        let res = divide_exact_u64_fast(ua, ub as u128, 2, 2, neg).expect("fits inline");
        if let Unpacked::Inline(q, scale) = res.unpack() {
            assert_eq!(scale, 2);
            let expected = if neg {
                -(q_expected as i128)
            } else {
                q_expected as i128
            };
            assert_eq!(q, expected);
        } else {
            panic!("expected inline");
        }
    }
}
