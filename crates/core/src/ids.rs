use std::fmt;

use uuid::Uuid;

macro_rules! define_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(Uuid);

        impl $name {
            /// Generates a new random (v4) identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Wraps an existing UUID.
            #[must_use]
            pub const fn from_uuid(id: Uuid) -> Self {
                Self(id)
            }

            /// Wraps raw bytes (useful for tests and deserialization).
            #[must_use]
            pub const fn from_bytes(bytes: [u8; 16]) -> Self {
                Self(Uuid::from_bytes(bytes))
            }

            /// The underlying UUID.
            #[must_use]
            pub const fn as_uuid(&self) -> Uuid {
                self.0
            }

            /// Raw bytes in network order.
            #[must_use]
            pub const fn to_bytes(self) -> [u8; 16] {
                *self.0.as_bytes()
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

define_id!(
    /// Identifies a notebook.
    NotebookId
);
define_id!(
    /// Identifies a page.
    PageId
);
define_id!(
    /// Identifies a vector object inside a page scene.
    ObjectId
);

#[cfg(test)]
mod tests {
    use super::ObjectId;

    #[test]
    fn round_trip_bytes() {
        let id = ObjectId::new();
        let restored = ObjectId::from_bytes(id.to_bytes());
        assert_eq!(id, restored);
        assert_ne!(ObjectId::new(), ObjectId::new());
    }

    #[test]
    fn deterministic_construction() {
        let id = ObjectId::from_bytes([7; 16]);
        assert_eq!(id.as_uuid().as_bytes(), &[7; 16]);
    }
}
