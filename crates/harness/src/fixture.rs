//! Account fixtures whose owner, signer, writable, address, and data can be set independently.

use propamm_core::AccountDiscriminator;
use solana_account::Account;
use solana_instruction::AccountMeta;
use solana_pubkey::Pubkey;

use crate::{
    constants::{
        ACCOUNT_DISCRIMINATOR_OFFSET, MINT_ACCOUNT_LEN, MINT_DECIMALS_OFFSET,
        MINT_IS_INITIALIZED_OFFSET, MINT_SUPPLY_OFFSET, TOKEN_ACCOUNT_AMOUNT_OFFSET,
        TOKEN_ACCOUNT_LEN, TOKEN_ACCOUNT_MINT_OFFSET, TOKEN_ACCOUNT_OWNER_OFFSET,
        TOKEN_ACCOUNT_STATE_INITIALIZED, TOKEN_ACCOUNT_STATE_OFFSET,
    },
    error::HarnessError,
};

/// One account plus the instruction flags later tests may flip on their own.
#[derive(Debug)]
pub struct AccountFixture {
    /// Account address. Callers may replace this with a PDA or a wrong address.
    pub address: Pubkey,
    /// Lamports held by the account.
    pub lamports: u64,
    /// Raw account data.
    pub data: Vec<u8>,
    /// Program that owns the account.
    pub owner: Pubkey,
    /// Whether the runtime treats the account as executable.
    pub executable: bool,
    /// Whether the instruction marks the account as a signer.
    pub is_signer: bool,
    /// Whether the instruction marks the account as writable.
    pub is_writable: bool,
}

impl AccountFixture {
    /// Create a fixture with empty data and the supplied address, owner, and lamports.
    pub fn new(address: Pubkey, owner: Pubkey, lamports: u64, data: Vec<u8>) -> Self {
        Self {
            address,
            lamports,
            data,
            owner,
            executable: false,
            is_signer: false,
            is_writable: false,
        }
    }

    /// Replace the account owner.
    pub fn with_owner(mut self, owner: Pubkey) -> Self {
        self.owner = owner;
        self
    }

    /// Set the instruction signer flag.
    pub fn with_signer(mut self, is_signer: bool) -> Self {
        self.is_signer = is_signer;
        self
    }

    /// Set the instruction writable flag.
    pub fn with_writable(mut self, is_writable: bool) -> Self {
        self.is_writable = is_writable;
        self
    }

    /// Mark the account executable, as a loaded program account is.
    pub fn with_executable(mut self, executable: bool) -> Self {
        self.executable = executable;
        self
    }

    /// Replace the account address, including a PDA or a deliberately wrong key.
    pub fn with_address(mut self, address: Pubkey) -> Self {
        self.address = address;
        self
    }

    /// Replace the raw account data.
    pub fn with_data(mut self, data: Vec<u8>) -> Self {
        self.data = data;
        self
    }

    /// Write a one-byte [`AccountDiscriminator`] at byte 0.
    pub fn with_discriminator(
        mut self,
        discriminator: AccountDiscriminator,
    ) -> Result<Self, HarnessError> {
        match self.data.get_mut(ACCOUNT_DISCRIMINATOR_OFFSET) {
            Some(byte) => {
                *byte = discriminator.as_u8();
                Ok(self)
            }
            None => Err(HarnessError::EmptyAccountData),
        }
    }

    /// Overwrite the mint field of a token account.
    pub fn with_mint(mut self, mint: Pubkey) -> Result<Self, HarnessError> {
        write_pubkey(
            &mut self.data,
            TOKEN_ACCOUNT_MINT_OFFSET,
            &mint,
            TOKEN_ACCOUNT_LEN,
        )?;
        Ok(self)
    }

    /// Overwrite the token-account owner field.
    pub fn with_token_owner(mut self, token_owner: Pubkey) -> Result<Self, HarnessError> {
        write_pubkey(
            &mut self.data,
            TOKEN_ACCOUNT_OWNER_OFFSET,
            &token_owner,
            TOKEN_ACCOUNT_LEN,
        )?;
        Ok(self)
    }

    /// Overwrite the token-account amount.
    pub fn with_token_amount(mut self, amount: u64) -> Result<Self, HarnessError> {
        if self.data.len() < TOKEN_ACCOUNT_LEN {
            return Err(HarnessError::AccountDataTooShort {
                needed: TOKEN_ACCOUNT_LEN,
                actual: self.data.len(),
            });
        }
        let end = TOKEN_ACCOUNT_AMOUNT_OFFSET + 8;
        self.data[TOKEN_ACCOUNT_AMOUNT_OFFSET..end].copy_from_slice(&amount.to_le_bytes());
        Ok(self)
    }

    /// Convert the fixture into a Mollusk account.
    pub fn to_account(&self) -> Account {
        Account {
            lamports: self.lamports,
            data: self.data.clone(),
            owner: self.owner,
            executable: self.executable,
            rent_epoch: 0,
        }
    }

    /// Instruction metadata using this fixture's signer and writable flags.
    pub fn meta(&self) -> AccountMeta {
        AccountMeta {
            pubkey: self.address,
            is_signer: self.is_signer,
            is_writable: self.is_writable,
        }
    }
}

/// Program-owned account with `account_len` zeroed bytes and `discriminator` at byte 0.
pub fn program_account_fixture(
    address: Pubkey,
    program_id: Pubkey,
    discriminator: AccountDiscriminator,
    account_len: usize,
    lamports: u64,
) -> Result<AccountFixture, HarnessError> {
    if account_len == 0 {
        return Err(HarnessError::ZeroAccountLength);
    }
    let mut data = vec![0u8; account_len];
    data[ACCOUNT_DISCRIMINATOR_OFFSET] = discriminator.as_u8();
    Ok(AccountFixture::new(address, program_id, lamports, data).with_writable(true))
}

/// Empty writable account at `address`. Create uses this shape for pool and vault PDAs.
pub fn uninitialized_fixture(address: Pubkey, owner: Pubkey) -> AccountFixture {
    AccountFixture::new(address, owner, 0, Vec::new()).with_writable(true)
}

/// Executable program account named by a CPI.
pub fn executable_program_fixture(address: Pubkey, owner: Pubkey, lamports: u64) -> AccountFixture {
    AccountFixture::new(address, owner, lamports, Vec::new()).with_executable(true)
}

/// SPL Token mint fixture. `token_program_id` is the account owner.
pub fn mint_fixture(
    address: Pubkey,
    token_program_id: Pubkey,
    decimals: u8,
    supply: u64,
    lamports: u64,
) -> AccountFixture {
    let mut data = vec![0u8; MINT_ACCOUNT_LEN];
    data[MINT_SUPPLY_OFFSET..MINT_SUPPLY_OFFSET + 8].copy_from_slice(&supply.to_le_bytes());
    data[MINT_DECIMALS_OFFSET] = decimals;
    data[MINT_IS_INITIALIZED_OFFSET] = 1;
    AccountFixture::new(address, token_program_id, lamports, data)
}

/// SPL Token vault fixture. Mint, token owner, and amount can be replaced later.
pub fn vault_fixture(
    address: Pubkey,
    token_program_id: Pubkey,
    mint: Pubkey,
    token_owner: Pubkey,
    amount: u64,
    lamports: u64,
) -> AccountFixture {
    let mut data = vec![0u8; TOKEN_ACCOUNT_LEN];
    data[TOKEN_ACCOUNT_MINT_OFFSET..TOKEN_ACCOUNT_MINT_OFFSET + 32].copy_from_slice(mint.as_ref());
    data[TOKEN_ACCOUNT_OWNER_OFFSET..TOKEN_ACCOUNT_OWNER_OFFSET + 32]
        .copy_from_slice(token_owner.as_ref());
    data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]
        .copy_from_slice(&amount.to_le_bytes());
    data[TOKEN_ACCOUNT_STATE_OFFSET] = TOKEN_ACCOUNT_STATE_INITIALIZED;
    AccountFixture::new(address, token_program_id, lamports, data).with_writable(true)
}

fn write_pubkey(
    data: &mut [u8],
    offset: usize,
    key: &Pubkey,
    needed: usize,
) -> Result<(), HarnessError> {
    if data.len() < needed {
        return Err(HarnessError::AccountDataTooShort {
            needed,
            actual: data.len(),
        });
    }
    data[offset..offset + 32].copy_from_slice(key.as_ref());
    Ok(())
}
