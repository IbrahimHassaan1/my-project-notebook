use thiserror::Error;

use ink_core::ObjectId;

/// Errors produced by applying changes and driving the history stack.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum StateError {
    /// A change referenced an object that is not in the scene.
    #[error("object {0} not found in scene")]
    ObjectNotFound(ObjectId),
    /// A change tried to insert an object whose id is already present.
    #[error("object {0} is already present in the scene")]
    DuplicateObject(ObjectId),
    /// A text change referenced an object that is not a text object.
    #[error("object {0} is not a text object")]
    NotTextObject(ObjectId),
    /// A recorded change does not match the current document state; the
    /// history was built against a different version of the document.
    #[error("history entry for object {0} does not match the current document state")]
    HistoryInconsistent(ObjectId),
}
