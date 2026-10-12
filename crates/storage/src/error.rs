use thiserror::Error;

/// Errors produced by the binary format codec.
///
/// Every variant is produced by *rejecting* input; the decoder never panics
/// on malformed data (corrupted-input acceptance criterion).
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FormatError {
    /// The file does not start with the `INKF` magic.
    #[error("bad magic: not an Inkfinity file")]
    BadMagic,
    /// The file was written by a newer build than this one.
    #[error("format version {found} is newer than supported version {supported}")]
    FromFuture {
        /// Version found in the file.
        found: u16,
        /// Highest version this build understands.
        supported: u16,
    },
    /// No migration path exists for the file's version.
    #[error("no migration path from format version {0}")]
    NoMigration(u16),
    /// The payload checksum did not match.
    #[error("payload checksum mismatch (expected {expected:#010x}, computed {actual:#010x})")]
    CrcMismatch {
        /// Checksum stored in the file.
        expected: u32,
        /// Checksum computed from the payload bytes.
        actual: u32,
    },
    /// The stored length fields are inconsistent with the actual data.
    #[error("length fields are inconsistent: {0}")]
    LengthMismatch(String),
    /// The byte stream ended prematurely.
    #[error("unexpected end of data")]
    Truncated,
    /// A numeric coordinate was NaN or infinite.
    #[error("non-finite numeric value in file")]
    NonFiniteValue,
    /// A varint was encoded with more than 10 bytes (integer overflow).
    #[error("malformed varint")]
    MalformedVarint,
    /// A discriminated union (enum tag) held an unknown value.
    #[error("unknown {what} tag {value}")]
    UnknownTag {
        /// What kind of tag (record, paint, ...).
        what: &'static str,
        /// The unknown value.
        value: u8,
    },
    /// A string field was not valid UTF-8.
    #[error("invalid UTF-8 in string field")]
    InvalidUtf8,
    /// A reserved field held a non-zero value (strict forward compatibility).
    #[error("reserved field {field} must be zero, found {value}")]
    ReservedField {
        /// Field name.
        field: &'static str,
        /// The unexpected value.
        value: u64,
    },
    /// A model-level validation failed after decoding.
    #[error("decoded document failed validation: {0}")]
    Validation(String),
    /// Bytes remained after the payload was fully decoded.
    #[error("{0} trailing bytes after payload")]
    TrailingBytes(usize),
}

/// Errors produced by the persistence layer.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Underlying filesystem failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// A file failed to decode.
    #[error("corrupt file {path}: {source}")]
    Corrupt {
        /// Path of the offending file.
        path: std::path::PathBuf,
        /// Codec error.
        source: FormatError,
    },
    /// A model could not be encoded (invalid data was passed in).
    #[error("cannot encode: {0}")]
    InvalidData(FormatError),
    /// The requested notebook does not exist in the store.
    #[error("notebook {0} not found")]
    NotebookNotFound(uuid::Uuid),
    /// The requested page does not exist in the store.
    #[error("page {0} not found")]
    PageNotFound(uuid::Uuid),
    /// The operation is not valid in the current state.
    #[error("invalid operation: {0}")]
    InvalidOperation(String),
}
