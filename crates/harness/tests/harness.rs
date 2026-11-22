//! Acceptance tests for the local SVM harness.

use std::path::PathBuf;

use harness::{
    env_search_dir, program_account_fixture, AccountDiscriminator, Harness, HarnessConfig,
    InstructionResult, ProgramResult, POOL_ACCOUNT_LEN,
};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader_upgradeable, sysvar};

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = env_search_dir("SBF_OUT_DIR") {
        dirs.push(dir);
    }
    if let Some(dir) = env_search_dir("BPF_OUT_DIR") {
        dirs.push(dir);
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy"));
    dirs
}

fn config(program_id: Pubkey) -> HarnessConfig {
    HarnessConfig {
        program_id,
        loader_id: bpf_loader_upgradeable::id(),
        program_name: String::from("program"),
        elf_path: None,
        elf_search_dirs: search_dirs(),
        clock_sysvar_id: sysvar::clock::id(),
        instructions_sysvar_id: sysvar::instructions::id(),
        last_restart_sysvar_id: sysvar::last_restart_slot::id(),
        sysvar_owner_id: sysvar::id(),
    }
}

fn load_harness() -> Harness {
    Harness::load(config(Pubkey::new_unique())).expect("harness loads the program ELF")
}

#[test]
fn harness_loads_program() {
    let mut harness = load_harness();
    let account_key = Pubkey::new_unique();
    let lamports = harness.rent_exempt_lamports(POOL_ACCOUNT_LEN);
    let fixture = program_account_fixture(
        account_key,
        harness.program_id(),
        AccountDiscriminator::Pool,
        POOL_ACCOUNT_LEN,
        lamports,
    )
    .expect("pool fixture");
    harness.fund(&fixture);

    // A known instruction runs and a rejected call leaves the funded account unchanged.
    let instruction = Instruction::new_with_bytes(
        harness.program_id(),
        &[propamm_core::Instruction::ClearQuoteSequence.as_u8()],
        vec![fixture.meta()],
    );
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission");
    assert_ne!(result.program_result, ProgramResult::Success);
    let post = harness
        .account(&account_key)
        .expect("post-state contains the funded account");
    assert_eq!(post.owner, harness.program_id());
    assert_eq!(post.data.len(), POOL_ACCOUNT_LEN);
    assert_eq!(post.data[0], AccountDiscriminator::Pool.as_u8());
    assert_resulting_account(&result, &account_key);
}

#[test]
fn harness_can_warp_clock_slot() {
    let mut harness = load_harness();
    let start = harness.clock().slot;
    let target = start + 250;
    harness
        .warp_clock_slot(target)
        .expect("clock warp succeeds");
    assert_eq!(harness.clock().slot, target);

    let clock_fixture = harness.clock_sysvar_fixture().expect("clock fixture");
    harness.fund(&clock_fixture);
    let stored = harness
        .account(&clock_fixture.address)
        .expect("clock sysvar is funded");
    let decoded = harness::decode_clock(stored).expect("clock sysvar decodes");
    assert_eq!(decoded.slot, target);
}

#[test]
fn harness_exposes_instructions_and_restart_sysvars() {
    let mut harness = load_harness();
    harness
        .set_last_restart_slot(42)
        .expect("restart slot can be set");

    let restart = harness
        .last_restart_sysvar_fixture()
        .expect("last-restart fixture");
    assert_eq!(restart.address, sysvar::last_restart_slot::id());
    harness.fund(&restart);
    let restart_account = harness
        .account(&restart.address)
        .expect("last-restart sysvar is funded");
    let decoded =
        harness::decode_last_restart_slot(restart_account).expect("restart sysvar decodes");
    assert_eq!(decoded.last_restart_slot, 42);

    let dummy = Instruction::new_with_bytes(harness.program_id(), &[0], Vec::new());
    let instructions = harness
        .instructions_sysvar_fixture(&[dummy])
        .expect("instructions fixture");
    assert_eq!(instructions.address, sysvar::instructions::id());
    assert!(!instructions.data.is_empty());
    harness.fund(&instructions);
    let stored = harness
        .account(&instructions.address)
        .expect("instructions sysvar is funded");
    assert_eq!(stored.data, instructions.data);
}

#[test]
fn fixture_fields_can_be_set_independently() {
    let program_id = Pubkey::new_unique();
    let other_owner = Pubkey::new_unique();
    let other_address = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let vault_key = Pubkey::new_unique();
    let token_program = Pubkey::new_unique();
    let token_owner = Pubkey::new_unique();

    let mut pool = program_account_fixture(
        Pubkey::new_unique(),
        program_id,
        AccountDiscriminator::Pool,
        POOL_ACCOUNT_LEN,
        1,
    )
    .expect("pool fixture")
    .with_owner(other_owner)
    .with_signer(true)
    .with_writable(false)
    .with_address(other_address);
    pool.data[0] = 2;
    assert_eq!(pool.owner, other_owner);
    assert!(pool.is_signer);
    assert!(!pool.is_writable);
    assert_eq!(pool.address, other_address);
    assert_eq!(pool.data[0], 2);

    let vault = harness::vault_fixture(
        vault_key,
        token_program,
        Pubkey::new_unique(),
        token_owner,
        7,
        1,
    )
    .with_mint(mint)
    .expect("mint override")
    .with_address(other_address);
    assert_eq!(vault.owner, token_program);
    assert_eq!(&vault.data[0..32], mint.as_ref());
    assert_eq!(vault.address, other_address);

    let sysvar = harness::sysvar_fixture(sysvar::clock::id(), sysvar::id(), 1, vec![1, 2, 3])
        .with_address(other_address)
        .with_owner(other_owner);
    assert_eq!(sysvar.address, other_address);
    assert_eq!(sysvar.owner, other_owner);
}

fn assert_resulting_account(result: &InstructionResult, address: &Pubkey) {
    assert!(
        result.get_account(address).is_some(),
        "instruction result includes post-state for the submitted account"
    );
}
