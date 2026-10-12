//! The versioned `INKF` binary file container.
//!
//! ```text
//! offset  size  field
//! 0       4     magic "INKF"
//! 4       2     format version (u16 LE)
//! 6       1     file kind (1 = notebook index, 2 = page)
//! 7       1     flags (must be 0)
//! 8       8     payload length in bytes (u64 LE)
//! 16      4     payload CRC-32 (u32 LE, IEEE, over the payload bytes)
//! 20      N     payload (kind-specific, see docs/architecture/geometry-format.md)
//! ```
//!
//! Decoding is strict: unknown kinds, non-zero flags, inconsistent lengths,
//! checksum mismatches and trailing bytes are all rejected with structured
//! errors (no panics, no partial state).

mod codec;
mod io;

pub use codec::{
    MAX_DASH_ENTRIES, MAX_GROUP_CHILDREN, MAX_MESH_VERTICES, MAX_METADATA_ENTRIES, MAX_OBJECTS,
    MAX_PAGES, MAX_PAINT_LAYERS, MAX_POINTS, MAX_STOPS, MAX_STRING_LEN, MAX_VERBS,
    decode_notebook_payload, decode_page_payload, encode_notebook_payload, encode_page_payload,
};
pub use io::{Decoder, Encoder, crc32};

use ink_core::{Notebook, Page};

use crate::error::FormatError;

/// File magic.
pub const MAGIC: [u8; 4] = *b"INKF";
/// Format version written by this build.
pub const CURRENT_VERSION: u16 = 2;
/// Fixed header size in bytes.
pub const HEADER_LEN: usize = 20;

/// What a file contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Notebook metadata + page index (`notebook.ink`).
    NotebookIndex = 1,
    /// A single page with its scene (`pages/<id>.inkp`).
    Page = 2,
}

impl FileKind {
    fn from_tag(tag: u8) -> Result<Self, FormatError> {
        match tag {
            1 => Ok(Self::NotebookIndex),
            2 => Ok(Self::Page),
            other => Err(FormatError::UnknownTag {
                what: "file kind",
                value: other,
            }),
        }
    }
}

/// Header information of an `INKF` file (without the payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileInfo {
    /// Format version stored in the file.
    pub version: u16,
    /// Kind of payload.
    pub kind: FileKind,
}

/// Sniffs magic, version and kind without verifying the payload CRC.
/// Used to route decoding through migration before full validation.
///
/// # Errors
/// [`FormatError::BadMagic`] or [`FormatError::Truncated`].
pub fn sniff(bytes: &[u8]) -> Result<FileInfo, FormatError> {
    if bytes.len() < HEADER_LEN {
        return Err(FormatError::Truncated);
    }
    if bytes[0..4] != MAGIC {
        return Err(FormatError::BadMagic);
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    let kind = FileKind::from_tag(bytes[6])?;
    let flags = bytes[7];
    if flags != 0 {
        return Err(FormatError::ReservedField {
            field: "flags",
            value: u64::from(flags),
        });
    }
    Ok(FileInfo { version, kind })
}

/// Assembles `header + payload` into a complete file buffer.
fn assemble(kind: FileKind, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&CURRENT_VERSION.to_le_bytes());
    out.push(kind as u8);
    out.push(0); // flags
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&crc32(payload).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Splits and verifies a complete file buffer into `(kind, version, payload)`.
fn split(bytes: &[u8]) -> Result<(FileKind, u16, &[u8]), FormatError> {
    let info = sniff(bytes)?;
    if info.version > CURRENT_VERSION {
        return Err(FormatError::FromFuture {
            found: info.version,
            supported: CURRENT_VERSION,
        });
    }
    let declared_len = u64::from_le_bytes(bytes[8..16].try_into().expect("header checked"));
    let stored_crc = u32::from_le_bytes(bytes[16..20].try_into().expect("header checked"));
    let payload = &bytes[HEADER_LEN..];
    if declared_len != payload.len() as u64 {
        return Err(FormatError::LengthMismatch(format!(
            "header declares {declared_len} payload bytes, file has {}",
            payload.len()
        )));
    }
    let computed = crc32(payload);
    if computed != stored_crc {
        return Err(FormatError::CrcMismatch {
            expected: stored_crc,
            actual: computed,
        });
    }
    Ok((info.kind, info.version, payload))
}

/// Migrates a payload from an older format version to the current one.
///
/// When the format gains version `n + 1`, add a `n => migrate_n_to_n1`
/// arm here. Migrations must be pure byte-to-byte transforms so they can be
/// unit-tested with frozen input/output fixtures.
fn migrate(kind: FileKind, from_version: u16, payload: Vec<u8>) -> Result<Vec<u8>, FormatError> {
    match from_version {
        // v2 added only new object-kind tag values (text objects); v1
        // payloads are byte-identical and decode as-is.
        1 => Ok(payload),
        v if v == CURRENT_VERSION => Ok(payload),
        other => {
            let _ = kind;
            Err(FormatError::NoMigration(other))
        }
    }
}

/// Encodes a page into a complete `INKF` page file.
///
/// # Errors
/// Propagates model validation errors.
pub fn encode_page(page: &Page) -> Result<Vec<u8>, FormatError> {
    let payload = encode_page_payload(page)?;
    Ok(assemble(FileKind::Page, &payload))
}

/// Decodes a complete `INKF` page file.
///
/// # Errors
/// Rejects wrong kinds, corrupt headers, checksum failures, version
/// mismatches without migration, malformed payloads and invalid models.
pub fn decode_page(bytes: &[u8]) -> Result<Page, FormatError> {
    let (kind, version, payload) = split(bytes)?;
    if kind != FileKind::Page {
        return Err(FormatError::UnknownTag {
            what: "file kind (expected page)",
            value: kind as u8,
        });
    }
    let payload = migrate(kind, version, payload.to_vec())?;
    decode_page_payload(&payload)
}

/// Encodes a notebook index into a complete `INKF` file.
///
/// # Errors
/// Propagates model validation errors.
pub fn encode_notebook(notebook: &Notebook) -> Result<Vec<u8>, FormatError> {
    let payload = encode_notebook_payload(notebook)?;
    Ok(assemble(FileKind::NotebookIndex, &payload))
}

/// Decodes a complete `INKF` notebook index file.
///
/// # Errors
/// Same strictness as [`decode_page`].
pub fn decode_notebook(bytes: &[u8]) -> Result<Notebook, FormatError> {
    let (kind, version, payload) = split(bytes)?;
    if kind != FileKind::NotebookIndex {
        return Err(FormatError::UnknownTag {
            what: "file kind (expected notebook index)",
            value: kind as u8,
        });
    }
    let payload = migrate(kind, version, payload.to_vec())?;
    decode_notebook_payload(&payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_rejects_small_and_bad_files() {
        assert_eq!(sniff(&[0u8; 4]), Err(FormatError::Truncated));
        let mut bytes = vec![0u8; HEADER_LEN];
        bytes[0..4].copy_from_slice(b"NOPE");
        assert_eq!(sniff(&bytes), Err(FormatError::BadMagic));
        bytes[0..4].copy_from_slice(b"INKF");
        bytes[6] = 99;
        assert!(matches!(sniff(&bytes), Err(FormatError::UnknownTag { .. })));
        bytes[6] = 1;
        bytes[7] = 3;
        assert!(matches!(
            sniff(&bytes),
            Err(FormatError::ReservedField { .. })
        ));
    }

    #[test]
    fn header_layout_is_stable() {
        let notebook = Notebook::new("X");
        let file = encode_notebook(&notebook).unwrap();
        assert_eq!(&file[0..4], b"INKF");
        assert_eq!(u16::from_le_bytes([file[4], file[5]]), CURRENT_VERSION);
        assert_eq!(file[6], FileKind::NotebookIndex as u8);
        assert_eq!(file[7], 0);
        let declared = u64::from_le_bytes(file[8..16].try_into().unwrap());
        assert_eq!(declared as usize, file.len() - HEADER_LEN);
        assert_eq!(
            u32::from_le_bytes(file[16..20].try_into().unwrap()),
            crc32(&file[HEADER_LEN..])
        );
    }

    #[test]
    fn future_version_is_rejected() {
        let notebook = Notebook::new("X");
        let mut file = encode_notebook(&notebook).unwrap();
        file[4] = 0xFF;
        file[5] = 0x7F; // version 32767
        assert!(matches!(
            decode_notebook(&file),
            Err(FormatError::FromFuture { .. })
        ));
    }

    #[test]
    fn wrong_kind_is_rejected() {
        let notebook = Notebook::new("X");
        let notebook_file = encode_notebook(&notebook).unwrap();
        assert!(matches!(
            decode_page(&notebook_file),
            Err(FormatError::UnknownTag { .. })
        ));
    }

    #[test]
    fn length_and_crc_mismatches_are_rejected() {
        let page = Page::new(ink_core::NotebookId::new(), "P");
        let file = encode_page(&page).unwrap();

        let mut truncated = file.clone();
        truncated.truncate(file.len() - 1);
        assert!(matches!(
            decode_page(&truncated),
            Err(FormatError::LengthMismatch(_))
        ));

        let mut length_lie = file.clone();
        length_lie[8] = length_lie[8].wrapping_add(1);
        assert!(matches!(
            decode_page(&length_lie),
            Err(FormatError::LengthMismatch(_))
        ));

        let mut crc_lie = file.clone();
        crc_lie[16] ^= 0x01;
        assert!(matches!(
            decode_page(&crc_lie),
            Err(FormatError::CrcMismatch { .. })
        ));

        let mut extra = file.clone();
        extra.push(0);
        assert!(matches!(
            decode_page(&extra),
            Err(FormatError::LengthMismatch(_))
        ));
    }

    #[test]
    fn single_bit_flips_are_always_rejected() {
        // Acceptance: corrupted files are rejected without a crash.
        let notebook = Notebook::new("Corruption target");
        let mut page = Page::new(notebook.id, "P");
        let mut path = ink_geometry::Path::new();
        path.move_to(ink_geometry::Vec2::new(1.25, 2.5));
        path.line_to(ink_geometry::Vec2::new(-3.75, 4e9));
        page.scene
            .insert(ink_core::VectorObject::new_path(path).with_name("obj"));
        let file = encode_page(&page).unwrap();

        let mut checked = 0usize;
        for byte_index in 0..file.len() {
            for bit in 0..8 {
                let mut mutated = file.clone();
                mutated[byte_index] ^= 1 << bit;
                // A flip inside the (unused) CRC field of the header could
                // theoretically evade detection only if CRC stayed equal;
                // CRC is taken over payload, so flips in the stored CRC
                // always mismatch. Any mutation must be rejected.
                let result = decode_page(&mutated);
                assert!(
                    result.is_err(),
                    "mutation at byte {byte_index} bit {bit} decoded"
                );
                checked += 1;
            }
        }
        assert!(checked >= file.len() * 8);
    }
}
