//! One-byte account discriminator for program-owned pool accounts.
//!
//! Pinocchio leaves account layout to the program. The pool account stores a
//! `u8` discriminator as its first byte. A call that reads a pool rejects any
//! other value.
//!
//! Vaults are token accounts, and clock / instructions / last-restart are
//! sysvars, so they do not carry this discriminator. Value `0` is reserved
//! for uninitialized account data.

/// Account type selected by the first byte of program-owned account data.
#[repr(u8)]
#[derive(Debug, Eq, PartialEq)]
pub enum AccountDiscriminator {
    /// Pool account.
    Pool = 1,
}

impl AccountDiscriminator {
    /// Every assigned account discriminator, in numeric order.
    pub const ALL: [AccountDiscriminator; 1] = [AccountDiscriminator::Pool];

    /// Encode this account type as its one-byte discriminator.
    pub const fn as_u8(&self) -> u8 {
        match self {
            Self::Pool => 1,
        }
    }

    /// Decode a one-byte account discriminator. Unknown values return `None`.
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Pool),
            _ => None,
        }
    }

    /// Read the discriminator from the first byte of account data.
    pub fn from_account_data(data: &[u8]) -> Option<Self> {
        if data.is_empty() {
            None
        } else {
            Self::from_u8(data[0])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AccountDiscriminator;

    #[test]
    fn type_tags_are_distinct() {
        let mut i = 0;
        while i < AccountDiscriminator::ALL.len() {
            let discriminator = &AccountDiscriminator::ALL[i];
            assert_ne!(
                discriminator.as_u8(),
                0,
                "discriminator 0 is reserved for uninitialized data"
            );
            assert_eq!(
                AccountDiscriminator::from_u8(discriminator.as_u8()).as_ref(),
                Some(discriminator)
            );
            let mut j = i + 1;
            while j < AccountDiscriminator::ALL.len() {
                assert_ne!(
                    AccountDiscriminator::ALL[i].as_u8(),
                    AccountDiscriminator::ALL[j].as_u8()
                );
                j += 1;
            }
            i += 1;
        }
        assert_eq!(AccountDiscriminator::from_u8(0), None);
        assert_eq!(AccountDiscriminator::from_account_data(&[]), None);
        assert_eq!(
            AccountDiscriminator::from_account_data(&[AccountDiscriminator::Pool.as_u8(), 9]),
            Some(AccountDiscriminator::Pool)
        );
    }
}
