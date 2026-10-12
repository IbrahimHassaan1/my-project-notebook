//! # ink-storage
//!
//! Two layers:
//!
//! 1. [`format`] — the versioned `INKF` binary container and the codec that
//!    serializes the [`ink_core`] document model. Decoding is strict and
//!    total: corrupted input is rejected with structured errors and can
//!    never panic.
//! 2. [`store`] — the directory-backed [`NotebookStore`] with atomic
//!    writes, crash recovery and fault injection for tests.
//!
//! The format layout is documented in `docs/architecture/geometry-format.md`.

pub mod format;
pub mod store;

mod error;

pub use error::{FormatError, StoreError};
pub use format::{
    CURRENT_VERSION, FileInfo, FileKind, HEADER_LEN, MAGIC, crc32, decode_notebook, decode_page,
    encode_notebook, encode_page, sniff,
};
pub use store::{Fault, NotebookStore, RepairReport};
