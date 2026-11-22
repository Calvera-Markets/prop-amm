//! Mollusk driver that loads the program, stores funded accounts, and submits instructions.

use std::collections::HashMap;

use mollusk_svm::{result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_clock::Clock;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use solana_sysvar::last_restart_slot::LastRestartSlot;

use crate::{
    config::HarnessConfig,
    elf::{read_program_elf, resolve_program_elf},
    error::HarnessError,
    fixture::AccountFixture,
    sysvar::{
        clock_sysvar_fixture, decode_clock, decode_last_restart_slot, instructions_sysvar_fixture,
        last_restart_sysvar_fixture,
    },
};

/// In-process SVM harness around one loaded program.
pub struct Harness {
    config: HarnessConfig,
    mollusk: Mollusk,
    accounts: HashMap<Pubkey, Account>,
}

impl Harness {
    /// Load the program ELF described by `config` and start with an empty account store.
    pub fn load(config: HarnessConfig) -> Result<Self, HarnessError> {
        let elf_path = resolve_program_elf(
            &config.program_name,
            config.elf_path.as_deref(),
            &config.elf_search_dirs,
        )?;
        let elf = read_program_elf(&elf_path)?;
        let mut mollusk = Mollusk::default();
        mollusk.add_program_with_loader_and_elf(&config.program_id, &config.loader_id, &elf);
        mollusk_svm_programs_token::token::add_program(&mut mollusk);
        mollusk_svm_programs_token::token2022::add_program(&mut mollusk);
        Ok(Self {
            config,
            mollusk,
            accounts: HashMap::new(),
        })
    }

    /// Configured program address.
    pub fn program_id(&self) -> Pubkey {
        self.config.program_id
    }

    /// Current clock sysvar.
    pub fn clock(&self) -> &Clock {
        self.mollusk.clock()
    }

    /// Current last-restart-slot sysvar.
    pub fn last_restart_slot(&self) -> &LastRestartSlot {
        &self.mollusk.sysvars().last_restart_slot
    }

    /// Rent-exempt minimum for `data_len` bytes under the harness rent sysvar.
    pub fn rent_exempt_lamports(&self, data_len: usize) -> u64 {
        self.mollusk.rent().minimum_balance(data_len)
    }

    /// Insert or replace a funded account.
    pub fn fund(&mut self, fixture: &AccountFixture) {
        self.accounts.insert(fixture.address, fixture.to_account());
    }

    /// Read a funded or post-instruction account.
    pub fn account(&self, address: &Pubkey) -> Option<&Account> {
        self.accounts.get(address)
    }

    /// Move the clock to `slot`. Earlier slots return [`HarnessError::WarpBackwards`].
    pub fn warp_clock_slot(&mut self, slot: u64) -> Result<(), HarnessError> {
        let current = self.mollusk.clock().slot;
        if slot < current {
            return Err(HarnessError::WarpBackwards {
                current,
                requested: slot,
            });
        }
        self.mollusk.warp_to_slot(slot);
        self.refresh_funded_sysvars()
    }

    /// Replace the last-restart-slot sysvar.
    pub fn set_last_restart_slot(&mut self, slot: u64) -> Result<(), HarnessError> {
        self.mollusk.sysvars_mut().last_restart_slot = LastRestartSlot {
            last_restart_slot: slot,
        };
        self.refresh_funded_sysvars()
    }

    /// Clock sysvar fixture using the harness clock and configured addresses.
    pub fn clock_sysvar_fixture(&self) -> Result<AccountFixture, HarnessError> {
        let lamports = self.rent_exempt_lamports(clock_data_len(self.clock())?);
        clock_sysvar_fixture(
            self.config.clock_sysvar_id,
            self.config.sysvar_owner_id,
            self.clock(),
            lamports,
        )
    }

    /// Last-restart sysvar fixture using the harness restart slot and configured addresses.
    pub fn last_restart_sysvar_fixture(&self) -> Result<AccountFixture, HarnessError> {
        let last_restart = self.last_restart_slot();
        let lamports = self.rent_exempt_lamports(last_restart_data_len(last_restart)?);
        last_restart_sysvar_fixture(
            self.config.last_restart_sysvar_id,
            self.config.sysvar_owner_id,
            last_restart,
            lamports,
        )
    }

    /// Instructions sysvar fixture for `instructions` at the configured sysvar address.
    pub fn instructions_sysvar_fixture(
        &self,
        instructions: &[Instruction],
    ) -> Result<AccountFixture, HarnessError> {
        let data = crate::sysvar::instructions_sysvar_data(instructions)?;
        let lamports = self.rent_exempt_lamports(data.len());
        instructions_sysvar_fixture(
            self.config.instructions_sysvar_id,
            self.config.sysvar_owner_id,
            instructions,
            lamports,
        )
    }

    /// Submit `instruction`, apply post-state to the account store, and return the result.
    pub fn process_instruction(
        &mut self,
        instruction: &Instruction,
    ) -> Result<InstructionResult, HarnessError> {
        self.ensure_referenced_sysvars(instruction)?;
        let accounts = self.collect_instruction_accounts(instruction)?;
        let result = self.mollusk.process_instruction(instruction, &accounts);
        self.apply_resulting_accounts(&result);
        Ok(result)
    }

    fn collect_instruction_accounts(
        &self,
        instruction: &Instruction,
    ) -> Result<Vec<(Pubkey, Account)>, HarnessError> {
        let mut accounts = Vec::with_capacity(instruction.accounts.len());
        let mut missing: Option<Pubkey> = None;
        let mut i = 0;
        while i < instruction.accounts.len() {
            let address = instruction.accounts[i].pubkey;
            match self.accounts.get(&address) {
                Some(account) => accounts.push((address, account.clone())),
                None => {
                    if missing.is_none() {
                        missing = Some(address);
                    }
                }
            }
            i += 1;
        }
        match missing {
            Some(address) => Err(HarnessError::MissingAccount { address }),
            None => Ok(accounts),
        }
    }

    fn ensure_referenced_sysvars(&mut self, instruction: &Instruction) -> Result<(), HarnessError> {
        let mut needs_clock = false;
        let mut needs_instructions = false;
        let mut needs_restart = false;
        let mut i = 0;
        while i < instruction.accounts.len() {
            let address = instruction.accounts[i].pubkey;
            if address == self.config.clock_sysvar_id && !self.accounts.contains_key(&address) {
                needs_clock = true;
            }
            if address == self.config.instructions_sysvar_id
                && !self.accounts.contains_key(&address)
            {
                needs_instructions = true;
            }
            if address == self.config.last_restart_sysvar_id
                && !self.accounts.contains_key(&address)
            {
                needs_restart = true;
            }
            i += 1;
        }
        if needs_clock {
            let fixture = self.clock_sysvar_fixture()?;
            self.fund(&fixture);
        }
        if needs_restart {
            let fixture = self.last_restart_sysvar_fixture()?;
            self.fund(&fixture);
        }
        if needs_instructions {
            let fixture = self.instructions_sysvar_fixture(std::slice::from_ref(instruction))?;
            self.fund(&fixture);
        }
        Ok(())
    }

    fn refresh_funded_sysvars(&mut self) -> Result<(), HarnessError> {
        if self.accounts.contains_key(&self.config.clock_sysvar_id) {
            let fixture = self.clock_sysvar_fixture()?;
            self.fund(&fixture);
        }
        if self
            .accounts
            .contains_key(&self.config.last_restart_sysvar_id)
        {
            let fixture = self.last_restart_sysvar_fixture()?;
            self.fund(&fixture);
        }
        Ok(())
    }

    fn apply_resulting_accounts(&mut self, result: &InstructionResult) {
        let mut i = 0;
        while i < result.resulting_accounts.len() {
            let (address, account) = &result.resulting_accounts[i];
            self.accounts.insert(*address, account.clone());
            i += 1;
        }
    }
}

/// Decode the clock sysvar stored at `address`, if present.
pub fn clock_from_store(
    harness: &Harness,
    address: &Pubkey,
) -> Result<Option<Clock>, HarnessError> {
    match harness.account(address) {
        Some(account) => Ok(Some(decode_clock(account)?)),
        None => Ok(None),
    }
}

/// Decode the last-restart sysvar stored at `address`, if present.
pub fn last_restart_from_store(
    harness: &Harness,
    address: &Pubkey,
) -> Result<Option<LastRestartSlot>, HarnessError> {
    match harness.account(address) {
        Some(account) => Ok(Some(decode_last_restart_slot(account)?)),
        None => Ok(None),
    }
}

fn clock_data_len(clock: &Clock) -> Result<usize, HarnessError> {
    match bincode::serialized_size(clock) {
        Ok(size) => Ok(size as usize),
        Err(_) => Err(HarnessError::SysvarDecode),
    }
}

fn last_restart_data_len(last_restart: &LastRestartSlot) -> Result<usize, HarnessError> {
    match bincode::serialized_size(last_restart) {
        Ok(size) => Ok(size as usize),
        Err(_) => Err(HarnessError::SysvarDecode),
    }
}
