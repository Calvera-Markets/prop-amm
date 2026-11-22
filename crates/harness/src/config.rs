//! Constructor arguments for the SVM harness and fixture helpers.

use std::path::PathBuf;

use solana_pubkey::Pubkey;

/// Addresses and paths required to load a program and label sysvar fixtures.
///
/// Every address is supplied by the caller so tests can substitute a wrong
/// program, loader, or sysvar independently.
#[derive(Debug)]
pub struct HarnessConfig {
    /// Program address the ELF is loaded under.
    pub program_id: Pubkey,
    /// Loader that owns the program account.
    pub loader_id: Pubkey,
    /// Program crate name used to find `{program_name}.so`.
    pub program_name: String,
    /// Explicit ELF path. When absent, [`Self::elf_search_dirs`] is searched.
    pub elf_path: Option<PathBuf>,
    /// Directories searched for `{program_name}.so` when `elf_path` is absent.
    pub elf_search_dirs: Vec<PathBuf>,
    /// Clock sysvar address.
    pub clock_sysvar_id: Pubkey,
    /// Instructions sysvar address.
    pub instructions_sysvar_id: Pubkey,
    /// Last-restart-slot sysvar address.
    pub last_restart_sysvar_id: Pubkey,
    /// Owner assigned to sysvar accounts.
    pub sysvar_owner_id: Pubkey,
}
