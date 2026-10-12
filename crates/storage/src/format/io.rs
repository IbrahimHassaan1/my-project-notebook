//! Primitive binary IO: LEB128 varints, little-endian scalars and CRC-32.
//!
//! The encoder is infallible (callers validate models first), the decoder is
//! total: every malformed input yields a [`FormatError`], never a panic.

use crate::error::FormatError;

/// IEEE CRC-32 (reflected, polynomial `0xEDB88320`) lookup table.
const CRC32_TABLE: [u32; 256] = build_crc32_table();

const fn build_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// Computes the CRC-32 checksum of `bytes`.
#[must_use]
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize];
    }
    !crc
}

/// A little-endian, append-only byte encoder.
///
/// All write methods are infallible; entry points validate model values
/// (finiteness, range) before encoding, and debug builds assert the
/// invariants that release builds trust.
#[derive(Debug, Default)]
pub struct Encoder {
    buf: Vec<u8>,
}

impl Encoder {
    /// Creates an empty encoder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Consumes the encoder and returns the written bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Number of bytes written so far.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Whether nothing has been written.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Writes a byte.
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    /// Writes a boolean as one byte.
    pub fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }

    /// Writes a little-endian `u16`.
    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Writes a little-endian `u32`.
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Writes a little-endian `u64`.
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Writes a little-endian `i64`.
    pub fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Writes an `f64`; debug builds assert finiteness.
    pub fn f64(&mut self, v: f64) {
        debug_assert!(v.is_finite(), "caller must validate before encoding: {v}");
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Writes an `f32`; debug builds assert finiteness.
    pub fn f32(&mut self, v: f32) {
        debug_assert!(v.is_finite(), "caller must validate before encoding: {v}");
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Writes an unsigned LEB128 varint.
    pub fn varint(&mut self, mut v: u64) {
        loop {
            let byte = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                self.buf.push(byte);
                break;
            }
            self.buf.push(byte | 0x80);
        }
    }

    /// Writes raw bytes.
    pub fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    /// Writes a length-prefixed UTF-8 string.
    pub fn string(&mut self, s: &str) {
        self.varint(s.len() as u64);
        self.bytes(s.as_bytes());
    }
}

/// A bounds-checked reader over a byte slice.
#[derive(Debug)]
pub struct Decoder<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    /// Creates a decoder over `data`.
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Bytes not yet consumed.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    /// Whether the decoder has consumed everything.
    #[must_use]
    pub fn is_at_end(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Errors unless every byte has been consumed.
    pub fn expect_end(&self) -> Result<(), FormatError> {
        if self.is_at_end() {
            Ok(())
        } else {
            Err(FormatError::TrailingBytes(self.remaining()))
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        if self.remaining() < n {
            return Err(FormatError::Truncated);
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    /// Reads a byte.
    pub fn u8(&mut self) -> Result<u8, FormatError> {
        Ok(self.take(1)?[0])
    }

    /// Reads a boolean byte (0 or 1; other values are rejected).
    pub fn bool(&mut self) -> Result<bool, FormatError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(FormatError::UnknownTag {
                what: "bool",
                value: other,
            }),
        }
    }

    /// Reads a little-endian `u16`.
    pub fn u16(&mut self) -> Result<u16, FormatError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// Reads a little-endian `u32`.
    pub fn u32(&mut self) -> Result<u32, FormatError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Reads a little-endian `u64`.
    pub fn u64(&mut self) -> Result<u64, FormatError> {
        let b = self.take(8)?;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(b);
        Ok(u64::from_le_bytes(arr))
    }

    /// Reads a little-endian `i64`.
    pub fn i64(&mut self) -> Result<i64, FormatError> {
        let b = self.take(8)?;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(b);
        Ok(i64::from_le_bytes(arr))
    }

    /// Reads an `f64`, rejecting non-finite values (NaN payloads, infinity).
    pub fn f64(&mut self) -> Result<f64, FormatError> {
        let b = self.take(8)?;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(b);
        let v = f64::from_le_bytes(arr);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(FormatError::NonFiniteValue)
        }
    }

    /// Reads an `f32`, rejecting non-finite values.
    pub fn f32(&mut self) -> Result<f32, FormatError> {
        let b = self.take(4)?;
        let mut arr = [0u8; 4];
        arr.copy_from_slice(b);
        let v = f32::from_le_bytes(arr);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(FormatError::NonFiniteValue)
        }
    }

    /// Reads an unsigned LEB128 varint (at most 10 bytes).
    pub fn varint(&mut self) -> Result<u64, FormatError> {
        let mut result = 0u64;
        let mut shift = 0u32;
        for _ in 0..10 {
            let byte = self.u8()?;
            if shift == 63 && byte > 1 {
                return Err(FormatError::MalformedVarint);
            }
            result |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(FormatError::MalformedVarint)
    }

    /// Reads a varint and converts it to `usize`.
    pub fn varint_usize(&mut self) -> Result<usize, FormatError> {
        usize::try_from(self.varint()?).map_err(|_| FormatError::MalformedVarint)
    }

    /// Reads `n` raw bytes.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        self.take(n)
    }

    /// Reads a length-prefixed UTF-8 string, enforcing `max_len` as a
    /// sanity bound against hostile length fields.
    pub fn string(&mut self, max_len: usize) -> Result<String, FormatError> {
        let len = self.varint_usize()?;
        if len > max_len {
            return Err(FormatError::LengthMismatch(format!(
                "string length {len} exceeds limit {max_len}"
            )));
        }
        let raw = self.take(len)?;
        std::str::from_utf8(raw)
            .map(str::to_owned)
            .map_err(|_| FormatError::InvalidUtf8)
    }

    /// Reads a fixed 16-byte array.
    pub fn array16(&mut self) -> Result<[u8; 16], FormatError> {
        let b = self.take(16)?;
        let mut arr = [0u8; 16];
        arr.copy_from_slice(b);
        Ok(arr)
    }
}

#[cfg(test)]
mod tests {
    use super::{Decoder, Encoder, crc32};
    use crate::error::FormatError;

    #[test]
    fn crc32_known_vector() {
        // Standard test vector: CRC-32("123456789") = 0xCBF43926.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn varint_round_trip() {
        let values = [
            0u64,
            1,
            127,
            128,
            300,
            16_383,
            16_384,
            u32::MAX as u64,
            u64::MAX / 2,
        ];
        for v in values {
            let mut enc = Encoder::new();
            enc.varint(v);
            let bytes = enc.into_bytes();
            let mut dec = Decoder::new(&bytes);
            assert_eq!(dec.varint().unwrap(), v);
            assert!(dec.is_at_end());
        }
    }

    #[test]
    fn scalars_round_trip() {
        let mut enc = Encoder::new();
        enc.u8(7);
        enc.bool(true);
        enc.u16(4096);
        enc.u32(123_456);
        enc.u64(u64::MAX - 1);
        enc.i64(-42);
        enc.f64(1.5e300);
        enc.f32(-0.25);
        enc.string("héllo ✓");
        let bytes = enc.into_bytes();
        let mut dec = Decoder::new(&bytes);
        assert_eq!(dec.u8().unwrap(), 7);
        assert!(dec.bool().unwrap());
        assert_eq!(dec.u16().unwrap(), 4096);
        assert_eq!(dec.u32().unwrap(), 123_456);
        assert_eq!(dec.u64().unwrap(), u64::MAX - 1);
        assert_eq!(dec.i64().unwrap(), -42);
        assert_eq!(dec.f64().unwrap(), 1.5e300);
        assert_eq!(dec.f32().unwrap(), -0.25);
        assert_eq!(dec.string(1000).unwrap(), "héllo ✓");
        assert!(dec.expect_end().is_ok());
    }

    #[test]
    fn decoder_rejects_truncation_at_every_point() {
        let mut enc = Encoder::new();
        enc.u32(0xDEAD_BEEF);
        enc.string("payload");
        enc.f64(3.5);
        let bytes = enc.into_bytes();
        for cut in 0..bytes.len() {
            let mut dec = Decoder::new(&bytes[..cut]);
            let mut ok = dec.u32().is_ok();
            if ok {
                ok = dec.string(100).is_ok();
            }
            if ok {
                ok = dec.f64().is_ok();
            }
            assert!(!ok, "truncation at {cut} must fail");
        }
    }

    #[test]
    fn decoder_rejects_non_finite_and_oversized_strings() {
        let mut enc = Encoder::new();
        // Bypass the encoder's finiteness assert to craft a hostile file.
        enc.bytes(&f64::NAN.to_le_bytes());
        let bytes = enc.into_bytes();
        assert_eq!(Decoder::new(&bytes).f64(), Err(FormatError::NonFiniteValue));

        let mut enc = Encoder::new();
        enc.string("tiny");
        let bytes = enc.into_bytes();
        assert!(matches!(
            Decoder::new(&bytes).string(2),
            Err(FormatError::LengthMismatch(_))
        ));
    }

    #[test]
    fn decoder_rejects_malformed_varint() {
        let bytes = [0x80u8; 11]; // 11 continuation bytes
        assert_eq!(
            Decoder::new(&bytes).varint(),
            Err(FormatError::MalformedVarint)
        );
        let bytes = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F];
        assert_eq!(
            Decoder::new(&bytes).varint(),
            Err(FormatError::MalformedVarint)
        );
    }

    #[test]
    fn trailing_bytes_are_detected() {
        let mut enc = Encoder::new();
        enc.u8(1);
        enc.bytes(&[0, 0]);
        let bytes = enc.into_bytes();
        let mut dec = Decoder::new(&bytes);
        assert_eq!(dec.u8().unwrap(), 1);
        assert_eq!(dec.expect_end(), Err(FormatError::TrailingBytes(2)));
    }
}
