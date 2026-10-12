use thiserror::Error;

use crate::ids::ObjectId;

/// Errors produced by the document model.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    /// A page was attached to a notebook that does not own it.
    #[error("page {page} does not belong to notebook {notebook}")]
    ForeignPage {
        /// The notebook the page was added to.
        notebook: uuid::Uuid,
        /// The offending page.
        page: uuid::Uuid,
    },
    /// An object reference could not be resolved.
    #[error("object {0} not found")]
    ObjectNotFound(ObjectId),
    /// An object in the scene is structurally invalid.
    #[error("object {id} is invalid: {detail}")]
    InvalidObject {
        /// Offending object.
        id: ObjectId,
        /// Human-readable detail.
        detail: String,
    },
    /// A scene-level invariant was violated.
    #[error("malformed scene: {0}")]
    MalformedScene(String),
}
