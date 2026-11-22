//! 32-byte account address.

/// Account address used by instruction builders and PDA derivation.
#[repr(transparent)]
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct Address([u8; 32]);

impl Address {
    /// Address from its 32 raw bytes.
    pub const fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Borrow the 32 raw bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl AsRef<[u8]> for Address {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
