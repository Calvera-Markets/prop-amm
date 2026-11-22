//! Deterministic fuzz of core instruction decoding and the short swap path.
//!
//! Each case is drawn from a fixed-seed generator. Malformed payloads and
//! malformed account sets must return an error. A success is allowed only
//! when a vault balance changes.

use core::mem::{offset_of, size_of};
use pinocchio::{
    account::{RuntimeAccount, NOT_BORROWED},
    error::ProgramError,
    sysvars::{
        clock::{Clock, CLOCK_ID},
        instructions::INSTRUCTIONS_ID,
    },
    AccountView, Address,
};
use pinocchio_token::state::{Mint, TokenAccount};
use program::{
    decode_advance_to_live_quotes, decode_clear_body, decode_curve_request, decode_deposit,
    decode_oracle_request, decode_publish_request, decode_request, decode_set_base_addend,
    decode_set_direction_scales, decode_set_ladder, decode_set_late_scale,
    decode_set_quote_divisor, decode_withdraw, parse_short_swap_body, process_instruction,
    AdvanceToLiveQuotesRequest, CommitCurveRequest, CommitOracleRequest, CreateRequest,
    DepositRequest, Pool, PropammError, PublishRequest, SetBaseAddendRequest,
    SetDirectionScalesRequest, SetLadderRequest, SetLateScaleRequest, SetQuoteDivisorRequest,
    SwapAccIdx, WithdrawRequest, LANDING_LIVE, LANDING_SETUP, LAST_RESTART_SLOT_ID,
    MINT_INITIALIZED, SHORT_SWAP_ACCOUNT_COUNT, SHORT_SWAP_BODY_LEN,
};
use propamm_core::{
    AccountDiscriminator, Instruction, MINT_DECIMALS_OFFSET, MINT_IS_INITIALIZED_OFFSET,
    POOL_ACCOUNT_LEN, POOL_SEED, TOKEN_ACCOUNT_AMOUNT_OFFSET, TOKEN_ACCOUNT_LEN,
    TOKEN_ACCOUNT_MINT_OFFSET,
};

const RANDOM_BODIES_PER_INSTRUCTION: usize = 4;
const RANDOM_SWAP_CASES: usize = 48;
const FUZZ_SEED: u64 = 0x51F0_5A91_C0DE_u64;

#[test]
fn fuzz_decode_no_panic() {
    let cores = core_instructions();
    let mut index = 0;
    while index < cores.len() {
        let instruction = &cores[index];
        let len = request_len(instruction);
        check_decode(instruction, &[]);
        check_decode(instruction, &[0x5A]);
        if len > 1 {
            check_decode(instruction, &vec![0u8; len - 1]);
        }
        check_decode(instruction, &vec![0u8; len]);
        check_decode(instruction, &vec![0xff; len]);
        check_decode(instruction, &vec![0u8; len + 1]);
        check_decode(instruction, &vec![0u8; len + 32]);
        check_decode(instruction, &vec![0u8; 4096]);
        let mut rng = Rng::new(FUZZ_SEED ^ (index as u64).wrapping_add(1));
        let mut round = 0;
        while round < RANDOM_BODIES_PER_INSTRUCTION {
            let body_len = rng.below(96);
            let mut body = vec![0u8; body_len];
            rng.fill(&mut body);
            check_decode(instruction, &body);
            round += 1;
        }
        index += 1;
    }

    let program_id = fuzz_program_id();
    let mut account = vec![OwnedAccount::new(
        Address::new_from_array([4u8; 32]),
        program_id,
        &[],
        false,
        false,
    )];
    let empty = execute(&program_id, &mut account, &[]);
    assert_eq!(
        empty,
        Err(ProgramError::from(PropammError::EmptyInstructionData))
    );
    let unknown = execute(&program_id, &mut account, &[30, 1, 2, 3]);
    assert_eq!(
        unknown,
        Err(ProgramError::from(PropammError::UnknownDiscriminator))
    );
    let high = execute(&program_id, &mut account, &[255]);
    assert_eq!(
        high,
        Err(ProgramError::from(PropammError::UnknownDiscriminator))
    );
    let no_accounts = execute(&program_id, &mut [], &[Instruction::CreatePool.as_u8()]);
    assert_eq!(
        no_accounts,
        Err(ProgramError::from(PropammError::MissingAccounts))
    );

    let mut rng = Rng::new(FUZZ_SEED ^ 0xD);
    let mut round = 0;
    while round < RANDOM_SWAP_CASES {
        let len = rng.below(128);
        let mut data = vec![0u8; len];
        rng.fill(&mut data);
        let result = execute(&program_id, &mut account, &data);
        assert!(
            result.is_err(),
            "arbitrary instruction {round} succeeded on one empty account"
        );
        round += 1;
    }
}

#[test]
fn fuzz_short_swap_no_panic() {
    let (program_id, base_accounts, base_data) = valid_short_swap();
    let _ = execute(&program_id, &mut base_accounts.clone(), &base_data);
    let mut rng = Rng::new(FUZZ_SEED ^ 0x55);
    let mut round = 0;
    while round < RANDOM_SWAP_CASES {
        let count = rng.below(SHORT_SWAP_ACCOUNT_COUNT + 4);
        let mut accounts = random_accounts(&mut rng, count);
        let mut data = vec![0u8; rng.below(64)];
        rng.fill(&mut data);
        let _ = execute(&program_id, &mut accounts, &data);
        let mut mutated = base_accounts.clone();
        mutate_random_account(&mut rng, &mut mutated);
        let mut body = base_data.clone();
        if rng.below(2) == 0 {
            body.truncate(rng.below(body.len() + 1));
        } else if !body.is_empty() {
            let at = rng.below(body.len());
            body[at] ^= rng.next_u8();
        }
        let _ = execute(&program_id, &mut mutated, &body);
        round += 1;
    }
}

#[test]
fn fuzz_short_swap_no_unexpected_success() {
    let (program_id, base_accounts, base_data) = valid_short_swap();
    check_swap(
        &program_id,
        &mut base_accounts.clone(),
        &base_data,
        false,
        Some(PropammError::QuoteFailed),
    );

    check_swap(
        &program_id,
        &mut base_accounts.clone(),
        &[],
        true,
        Some(PropammError::EmptyInstructionData),
    );
    check_swap(
        &program_id,
        &mut base_accounts.clone(),
        &[255, 0, 1],
        true,
        Some(PropammError::UnknownDiscriminator),
    );
    check_swap(
        &program_id,
        &mut base_accounts.clone(),
        &[Instruction::ShortSwap.as_u8()],
        true,
        Some(PropammError::InvalidSwapInstruction),
    );
    let mut extra = base_data.clone();
    extra.push(0xAB);
    check_swap(
        &program_id,
        &mut base_accounts.clone(),
        &extra,
        true,
        Some(PropammError::InvalidSwapInstruction),
    );
    let mut bad_direction = base_data.clone();
    bad_direction[SHORT_SWAP_BODY_LEN] = 4;
    check_swap(
        &program_id,
        &mut base_accounts.clone(),
        &bad_direction,
        true,
        Some(PropammError::BadDirection),
    );
    let mut direction_one = base_data.clone();
    direction_one[SHORT_SWAP_BODY_LEN] = 1;
    check_swap(
        &program_id,
        &mut base_accounts.clone(),
        &direction_one,
        false,
        Some(PropammError::QuoteFailed),
    );

    let mut dropped = base_accounts.clone();
    dropped.pop();
    check_swap(
        &program_id,
        &mut dropped,
        &base_data,
        true,
        Some(PropammError::InsufficientSwapAccounts),
    );
    check_swap(
        &program_id,
        &mut Vec::new(),
        &base_data,
        true,
        Some(PropammError::MissingAccounts),
    );

    let mut pool_frozen = base_accounts.clone();
    pool_frozen[SwapAccIdx::Pool as usize] =
        pool_frozen[SwapAccIdx::Pool as usize].with_writable(false);
    check_swap(
        &program_id,
        &mut pool_frozen,
        &base_data,
        true,
        Some(PropammError::AccountNotWritable),
    );
    let mut wrong_owner = base_accounts.clone();
    wrong_owner[SwapAccIdx::Pool as usize] =
        wrong_owner[SwapAccIdx::Pool as usize].with_owner(Address::new_from_array([8u8; 32]));
    check_swap(
        &program_id,
        &mut wrong_owner,
        &base_data,
        true,
        Some(PropammError::WrongPoolOwner),
    );
    let mut short_pool = base_accounts.clone();
    short_pool[SwapAccIdx::Pool as usize] =
        short_pool[SwapAccIdx::Pool as usize].with_data_len(POOL_ACCOUNT_LEN - 1);
    check_swap(
        &program_id,
        &mut short_pool,
        &base_data,
        true,
        Some(PropammError::WrongPoolLength),
    );
    let mut bad_tag = base_accounts.clone();
    bad_tag[SwapAccIdx::Pool as usize].data_bytes_mut()[0] = 2;
    check_swap(
        &program_id,
        &mut bad_tag,
        &base_data,
        true,
        Some(PropammError::WrongPoolTypeTag),
    );
    let mut bad_bump = base_accounts.clone();
    bad_bump[SwapAccIdx::Pool as usize].data_bytes_mut()[offset_of!(Pool, bump)] ^= 0x5A;
    check_swap(
        &program_id,
        &mut bad_bump,
        &base_data,
        true,
        Some(PropammError::WrongPoolPda),
    );
    write_pool_u64(
        &mut base_accounts.clone(),
        offset_of!(Pool, phase),
        9,
        &program_id,
        &base_data,
        PropammError::InvalidPoolData,
    );

    let mut short_vault = base_accounts.clone();
    short_vault[SwapAccIdx::VaultA as usize] =
        short_vault[SwapAccIdx::VaultA as usize].with_data_len(16);
    check_swap(
        &program_id,
        &mut short_vault,
        &base_data,
        true,
        Some(PropammError::InvalidTokenAccountData),
    );
    let mut vault_mint = base_accounts.clone();
    vault_mint[SwapAccIdx::VaultA as usize].data_bytes_mut()[TOKEN_ACCOUNT_MINT_OFFSET] ^= 0x11;
    check_swap(&program_id, &mut vault_mint, &base_data, false, None);
    let mut vault_frozen = base_accounts.clone();
    vault_frozen[SwapAccIdx::VaultA as usize] =
        vault_frozen[SwapAccIdx::VaultA as usize].with_writable(false);
    check_swap(
        &program_id,
        &mut vault_frozen,
        &base_data,
        true,
        Some(PropammError::AccountNotWritable),
    );
    let mut user_frozen = base_accounts.clone();
    user_frozen[SwapAccIdx::UserTokenA as usize] =
        user_frozen[SwapAccIdx::UserTokenA as usize].with_writable(false);
    check_swap(
        &program_id,
        &mut user_frozen,
        &base_data,
        true,
        Some(PropammError::TokenAccountNotWritable),
    );
    let mut bad_clock = base_accounts.clone();
    bad_clock[SwapAccIdx::Clock as usize] =
        bad_clock[SwapAccIdx::Clock as usize].with_address(Address::new_from_array([12u8; 32]));
    check_swap(
        &program_id,
        &mut bad_clock,
        &base_data,
        true,
        Some(PropammError::WrongClockSysvar),
    );
    let mut short_clock = base_accounts.clone();
    short_clock[SwapAccIdx::Clock as usize] =
        short_clock[SwapAccIdx::Clock as usize].with_data_len(4);
    check_swap(
        &program_id,
        &mut short_clock,
        &base_data,
        true,
        Some(PropammError::WrongClockSysvar),
    );
    let mut bad_ix = base_accounts.clone();
    bad_ix[SwapAccIdx::Instructions as usize] =
        bad_ix[SwapAccIdx::Instructions as usize].with_address(Address::new_from_array([13u8; 32]));
    check_swap(
        &program_id,
        &mut bad_ix,
        &base_data,
        true,
        Some(PropammError::WrongInstructionsSysvar),
    );
    let mut short_restart = base_accounts.clone();
    short_restart[SwapAccIdx::LastRestart as usize] =
        short_restart[SwapAccIdx::LastRestart as usize].with_data_len(2);
    check_swap(
        &program_id,
        &mut short_restart,
        &base_data,
        true,
        Some(PropammError::InvalidLastRestartSysvar),
    );
    let mut bad_token_program = base_accounts.clone();
    bad_token_program[SwapAccIdx::TokenProgramA as usize] = bad_token_program
        [SwapAccIdx::TokenProgramA as usize]
        .with_address(Address::new_from_array([14u8; 32]));
    check_swap(
        &program_id,
        &mut bad_token_program,
        &base_data,
        true,
        Some(PropammError::WrongVaultPda),
    );
    let mut raw_mint = base_accounts.clone();
    raw_mint[SwapAccIdx::MintA as usize].data_bytes_mut()[MINT_IS_INITIALIZED_OFFSET] = 0;
    check_swap(
        &program_id,
        &mut raw_mint,
        &base_data,
        true,
        Some(PropammError::InvalidMintData),
    );

    let mut priced = base_accounts.clone();
    priced[SwapAccIdx::Pool as usize].data_bytes_mut()[offset_of!(Pool, published_price)] ^= 0x3C;
    check_swap(&program_id, &mut priced, &base_data, false, None);
    let mut balances = base_accounts.clone();
    balances[SwapAccIdx::VaultB as usize].data_bytes_mut()[TOKEN_ACCOUNT_AMOUNT_OFFSET] ^= 0x7F;
    check_swap(&program_id, &mut balances, &base_data, false, None);

    let mut rng = Rng::new(FUZZ_SEED ^ 0x91);
    let mut round = 0;
    while round < RANDOM_SWAP_CASES {
        let mut data = vec![0u8; rng.below(48)];
        rng.fill(&mut data);
        if data.is_empty() {
            data.push(Instruction::ShortSwap.as_u8());
        }
        let mut accounts = if rng.below(2) == 0 {
            let mut mutated = base_accounts.clone();
            mutate_random_account(&mut rng, &mut mutated);
            mutated
        } else {
            {
                let count = rng.below(SHORT_SWAP_ACCOUNT_COUNT + 3);
                random_accounts(&mut rng, count)
            }
        };
        let malformed = short_swap_malformed(&data) || accounts_malformed(&program_id, &accounts);
        check_swap(&program_id, &mut accounts, &data, malformed, None);
        round += 1;
    }
}

fn write_pool_u64(
    accounts: &mut [OwnedAccount],
    offset: usize,
    value: u64,
    program_id: &Address,
    data: &[u8],
    expected: PropammError,
) {
    accounts[SwapAccIdx::Pool as usize].data_bytes_mut()[offset..offset + 8]
        .copy_from_slice(&value.to_le_bytes());
    check_swap(program_id, accounts, data, true, Some(expected));
}

fn check_decode(instruction: &Instruction, body: &[u8]) {
    let decoded = no_panic(|| decode_core(instruction, body));
    let expect = decoder_accepts(instruction, body);
    assert_eq!(
        decoded.is_ok(),
        expect,
        "discriminator {} length {} decode {}",
        instruction.as_u8(),
        body.len(),
        decoded.is_ok()
    );
    let program_id = fuzz_program_id();
    let mut accounts = vec![OwnedAccount::new(
        Address::new_from_array([4u8; 32]),
        program_id,
        &[],
        false,
        false,
    )];
    let data = instruction_bytes(instruction, body);
    let processed = execute(&program_id, &mut accounts, &data);
    assert!(
        processed.is_err(),
        "discriminator {} length {} succeeded",
        instruction.as_u8(),
        body.len()
    );
}

fn check_swap(
    program_id: &Address,
    accounts: &mut [OwnedAccount],
    data: &[u8],
    malformed: bool,
    expected: Option<PropammError>,
) {
    let before_a = amount_of(accounts, SwapAccIdx::VaultA as usize);
    let before_b = amount_of(accounts, SwapAccIdx::VaultB as usize);
    let result = execute(program_id, accounts, data);
    if let Some(error) = expected {
        assert_eq!(result, Err(ProgramError::from(error)));
    }
    if malformed {
        assert!(
            result.is_err(),
            "malformed short swap succeeded with {} accounts and {} instruction bytes",
            accounts.len(),
            data.len()
        );
    }
    if result.is_ok() {
        let after_a = amount_of(accounts, SwapAccIdx::VaultA as usize);
        let after_b = amount_of(accounts, SwapAccIdx::VaultB as usize);
        assert!(
            before_a != after_a || before_b != after_b,
            "short swap succeeded without moving vault balances"
        );
    }
}

fn decoder_accepts(instruction: &Instruction, body: &[u8]) -> bool {
    match instruction {
        Instruction::ClearQuoteSequence => body.is_empty(),
        Instruction::ShortSwap => {
            body.len() == SHORT_SWAP_BODY_LEN
                && (body[SHORT_SWAP_BODY_LEN - 1] == 0 || body[SHORT_SWAP_BODY_LEN - 1] == 1)
        }
        Instruction::CreatePool => {
            body.len() >= size_of::<CreateRequest>()
                && (body[0] == LANDING_SETUP || body[0] == LANDING_LIVE)
        }
        Instruction::SetBaseAddend
        | Instruction::SetLadder
        | Instruction::SetLateScale
        | Instruction::SetQuoteDivisor
        | Instruction::SetDirectionScales
        | Instruction::AdvanceToLiveQuotes => body.len() == request_len(instruction),
        Instruction::PublishPrice
        | Instruction::CommitCurve
        | Instruction::CommitOracle
        | Instruction::Withdraw
        | Instruction::Deposit => body.len() >= request_len(instruction),
    }
}

fn decode_core(instruction: &Instruction, body: &[u8]) -> Result<(), PropammError> {
    match instruction {
        Instruction::CreatePool => decode_request(body).map(|_| ()),
        Instruction::PublishPrice => decode_publish_request(body).map(|_| ()),
        Instruction::ClearQuoteSequence => decode_clear_body(body),
        Instruction::AdvanceToLiveQuotes => decode_advance_to_live_quotes(body).map(|_| ()),
        Instruction::SetQuoteDivisor => decode_set_quote_divisor(body).map(|_| ()),
        Instruction::ShortSwap => parse_short_swap_body(body).map(|_| ()),
        Instruction::SetBaseAddend => decode_set_base_addend(body).map(|_| ()),
        Instruction::SetLadder => decode_set_ladder(body).map(|_| ()),
        Instruction::SetLateScale => decode_set_late_scale(body).map(|_| ()),
        Instruction::SetDirectionScales => decode_set_direction_scales(body).map(|_| ()),
        Instruction::CommitCurve => decode_curve_request(body).map(|_| ()),
        Instruction::CommitOracle => decode_oracle_request(body).map(|_| ()),
        Instruction::Withdraw => decode_withdraw(body).map(|_| ()),
        Instruction::Deposit => decode_deposit(body).map(|_| ()),
    }
}

fn request_len(instruction: &Instruction) -> usize {
    match instruction {
        Instruction::CreatePool => size_of::<CreateRequest>(),
        Instruction::PublishPrice => size_of::<PublishRequest>(),
        Instruction::ClearQuoteSequence => 0,
        Instruction::AdvanceToLiveQuotes => size_of::<AdvanceToLiveQuotesRequest>(),
        Instruction::SetQuoteDivisor => size_of::<SetQuoteDivisorRequest>(),
        Instruction::ShortSwap => SHORT_SWAP_BODY_LEN,
        Instruction::SetBaseAddend => size_of::<SetBaseAddendRequest>(),
        Instruction::SetLadder => size_of::<SetLadderRequest>(),
        Instruction::SetLateScale => size_of::<SetLateScaleRequest>(),
        Instruction::SetDirectionScales => size_of::<SetDirectionScalesRequest>(),
        Instruction::CommitCurve => size_of::<CommitCurveRequest>(),
        Instruction::CommitOracle => size_of::<CommitOracleRequest>(),
        Instruction::Withdraw => size_of::<WithdrawRequest>(),
        Instruction::Deposit => size_of::<DepositRequest>(),
    }
}

fn short_swap_malformed(data: &[u8]) -> bool {
    if data.first() != Some(&Instruction::ShortSwap.as_u8()) {
        return true;
    }
    let body = &data[1..];
    body.len() != SHORT_SWAP_BODY_LEN
        || (body[SHORT_SWAP_BODY_LEN - 1] != 0 && body[SHORT_SWAP_BODY_LEN - 1] != 1)
}

fn accounts_malformed(program_id: &Address, accounts: &[OwnedAccount]) -> bool {
    if accounts.len() != SHORT_SWAP_ACCOUNT_COUNT {
        return true;
    }
    let pool = &accounts[SwapAccIdx::Pool as usize];
    if !pool.writable || pool.owner != *program_id || pool.data_len() != POOL_ACCOUNT_LEN {
        return true;
    }
    let data = pool.data_bytes();
    if data.first() != Some(&AccountDiscriminator::Pool.as_u8()) {
        return true;
    }
    let phase = u64::from_le_bytes(
        data[offset_of!(Pool, phase)..offset_of!(Pool, phase) + 8]
            .try_into()
            .expect("phase"),
    );
    if phase > 2 {
        return true;
    }
    let clock = &accounts[SwapAccIdx::Clock as usize];
    let instructions = &accounts[SwapAccIdx::Instructions as usize];
    let restart = &accounts[SwapAccIdx::LastRestart as usize];
    if clock.address != CLOCK_ID || clock.data_len() < Clock::LEN {
        return true;
    }
    if instructions.address != INSTRUCTIONS_ID {
        return true;
    }
    if restart.address != LAST_RESTART_SLOT_ID || restart.data_len() != 8 {
        return true;
    }
    let vault_a = &accounts[SwapAccIdx::VaultA as usize];
    let vault_b = &accounts[SwapAccIdx::VaultB as usize];
    if !vault_a.writable || vault_a.data_len() < TokenAccount::LEN {
        return true;
    }
    if !vault_b.writable || vault_b.data_len() < TokenAccount::LEN {
        return true;
    }
    false
}

fn valid_short_swap() -> (Address, Vec<OwnedAccount>, Vec<u8>) {
    let program_id = fuzz_program_id();
    let token_program = pinocchio_token::id();
    let fallback = Address::new_from_array([3u8; 32]);
    let mint_a = Address::new_from_array([4u8; 32]);
    let mint_b = Address::new_from_array([5u8; 32]);
    let (pool_address, pool_bump) = find_pda(
        &[
            POOL_SEED,
            fallback.as_ref(),
            mint_b.as_ref(),
            mint_a.as_ref(),
        ],
        &program_id,
    );
    let (vault_a, _) = find_pda(
        &[
            pool_address.as_ref(),
            token_program.as_ref(),
            mint_a.as_ref(),
        ],
        &program_id,
    );
    let (vault_b, _) = find_pda(
        &[
            pool_address.as_ref(),
            token_program.as_ref(),
            mint_b.as_ref(),
        ],
        &program_id,
    );

    let mut pool_data = vec![0u8; POOL_ACCOUNT_LEN];
    pool_data[0] = AccountDiscriminator::Pool.as_u8();
    pool_data[offset_of!(Pool, bump)] = pool_bump;
    write_address(&mut pool_data, offset_of!(Pool, authority), &fallback);
    write_address(&mut pool_data, offset_of!(Pool, mint_a), &mint_a);
    write_address(&mut pool_data, offset_of!(Pool, mint_b), &mint_b);
    write_address(&mut pool_data, offset_of!(Pool, vault_a), &vault_a);
    write_address(&mut pool_data, offset_of!(Pool, vault_b), &vault_b);
    write_u64(&mut pool_data, offset_of!(Pool, quote_slot), 50);
    write_u64(&mut pool_data, offset_of!(Pool, max_age), 100);

    let source_authority = Address::new_from_array([15u8; 32]);
    let mut clock = vec![0u8; Clock::LEN];
    clock[..8].copy_from_slice(&60u64.to_le_bytes());
    let mut restart = [0u8; 8];
    restart.copy_from_slice(&40u64.to_le_bytes());

    let mut accounts = Vec::with_capacity(SHORT_SWAP_ACCOUNT_COUNT);
    accounts.push(OwnedAccount::new(
        Address::new_from_array([7u8; 32]),
        Address::new_from_array([0u8; 32]),
        &[],
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        pool_address,
        program_id,
        &pool_data,
        true,
        false,
    ));
    accounts.push(OwnedAccount::new(
        vault_a,
        token_program,
        &token_account_bytes(&mint_a, &pool_address, 20_000_000),
        true,
        false,
    ));
    accounts.push(OwnedAccount::new(
        vault_b,
        token_program,
        &token_account_bytes(&mint_b, &pool_address, 5_000_000),
        true,
        false,
    ));
    accounts.push(OwnedAccount::new(
        Address::new_from_array([10u8; 32]),
        token_program,
        &token_account_bytes(&mint_a, &source_authority, 1_000_000),
        true,
        false,
    ));
    accounts.push(OwnedAccount::new(
        Address::new_from_array([11u8; 32]),
        token_program,
        &token_account_bytes(&mint_b, &source_authority, 1_000_000),
        true,
        false,
    ));
    accounts.push(OwnedAccount::new(
        mint_a,
        token_program,
        &legacy_mint_bytes(),
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        mint_b,
        token_program,
        &legacy_mint_bytes(),
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        token_program,
        Address::new_from_array([0u8; 32]),
        &[],
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        token_program,
        Address::new_from_array([0u8; 32]),
        &[],
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        CLOCK_ID,
        Address::new_from_array([0u8; 32]),
        &clock,
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        INSTRUCTIONS_ID,
        Address::new_from_array([0u8; 32]),
        &[0, 0],
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        LAST_RESTART_SLOT_ID,
        Address::new_from_array([0u8; 32]),
        &restart,
        false,
        false,
    ));
    accounts.push(OwnedAccount::new(
        source_authority,
        Address::new_from_array([0u8; 32]),
        &[],
        false,
        true,
    ));

    let mut body = [0u8; SHORT_SWAP_BODY_LEN];
    body[..8].copy_from_slice(&1_000_000u64.to_le_bytes());
    let mut data = Vec::with_capacity(1 + SHORT_SWAP_BODY_LEN);
    data.push(Instruction::ShortSwap.as_u8());
    data.extend_from_slice(&body);
    (program_id, accounts, data)
}

fn legacy_mint_bytes() -> Vec<u8> {
    let mut data = vec![0u8; Mint::LEN];
    data[MINT_DECIMALS_OFFSET] = 6;
    data[MINT_IS_INITIALIZED_OFFSET] = MINT_INITIALIZED;
    data
}

fn token_account_bytes(mint: &Address, owner: &Address, amount: u64) -> Vec<u8> {
    let mut data = vec![0u8; TokenAccount::LEN];
    data[TOKEN_ACCOUNT_MINT_OFFSET..TOKEN_ACCOUNT_MINT_OFFSET + 32].copy_from_slice(mint.as_ref());
    let owner_at = TOKEN_ACCOUNT_AMOUNT_OFFSET - 32;
    data[owner_at..owner_at + 32].copy_from_slice(owner.as_ref());
    data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]
        .copy_from_slice(&amount.to_le_bytes());
    data
}

fn write_u64(data: &mut [u8], offset: usize, value: u64) {
    data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn random_accounts(rng: &mut Rng, count: usize) -> Vec<OwnedAccount> {
    let mut accounts = Vec::with_capacity(count);
    let mut index = 0;
    while index < count {
        let mut address = [0u8; 32];
        let mut owner = [0u8; 32];
        rng.fill(&mut address);
        rng.fill(&mut owner);
        let len = rng.below(80);
        let mut data = vec![0u8; len];
        rng.fill(&mut data);
        accounts.push(OwnedAccount::new(
            Address::new_from_array(address),
            Address::new_from_array(owner),
            &data,
            rng.below(2) == 1,
            false,
        ));
        index += 1;
    }
    accounts
}

fn mutate_random_account(rng: &mut Rng, accounts: &mut [OwnedAccount]) {
    if accounts.is_empty() {
        return;
    }
    let index = rng.below(accounts.len());
    let account = &mut accounts[index];
    if account.data_len() == 0 {
        account.writable = !account.writable;
        account.rebuild();
    } else {
        let at = rng.below(account.data_len());
        account.data_bytes_mut()[at] ^= rng.next_u8() | 1;
    }
}

fn amount_of(accounts: &[OwnedAccount], index: usize) -> Option<[u8; 8]> {
    let account = accounts.get(index)?;
    let data = account.data_bytes();
    if data.len() < TOKEN_ACCOUNT_AMOUNT_OFFSET + 8 {
        return None;
    }
    let mut amount = [0u8; 8];
    amount.copy_from_slice(&data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]);
    Some(amount)
}

fn execute(
    program_id: &Address,
    accounts: &mut [OwnedAccount],
    data: &[u8],
) -> Result<(), ProgramError> {
    no_panic(|| {
        let views: Vec<AccountView> = accounts.iter_mut().map(OwnedAccount::view).collect();
        process_instruction(program_id, &views, data)
    })
}

fn no_panic<T>(f: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(_) => panic!("fuzz input panicked"),
    }
}

fn instruction_bytes(instruction: &Instruction, body: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(1 + body.len());
    data.push(instruction.as_u8());
    data.extend_from_slice(body);
    data
}

fn find_pda(seeds: &[&[u8]], program_id: &Address) -> (Address, u8) {
    Address::try_find_program_address(seeds, program_id).expect("program address")
}

fn write_address(data: &mut [u8], offset: usize, address: &Address) {
    data[offset..offset + 32].copy_from_slice(address.as_ref());
}

fn fuzz_program_id() -> Address {
    Address::new_from_array([9u8; 32])
}

fn core_instructions() -> [Instruction; 14] {
    [
        Instruction::CreatePool,
        Instruction::PublishPrice,
        Instruction::ClearQuoteSequence,
        Instruction::AdvanceToLiveQuotes,
        Instruction::SetQuoteDivisor,
        Instruction::ShortSwap,
        Instruction::SetBaseAddend,
        Instruction::SetLadder,
        Instruction::SetLateScale,
        Instruction::SetDirectionScales,
        Instruction::CommitCurve,
        Instruction::CommitOracle,
        Instruction::Withdraw,
        Instruction::Deposit,
    ]
}

struct OwnedAccount {
    address: Address,
    owner: Address,
    writable: bool,
    signer: bool,
    data_len: usize,
    words: Vec<u64>,
}

impl Clone for OwnedAccount {
    fn clone(&self) -> Self {
        Self {
            address: self.address,
            owner: self.owner,
            writable: self.writable,
            signer: self.signer,
            data_len: self.data_len,
            words: self.words.clone(),
        }
    }
}

impl OwnedAccount {
    fn new(address: Address, owner: Address, data: &[u8], writable: bool, signer: bool) -> Self {
        let mut account = Self {
            address,
            owner,
            writable,
            signer,
            data_len: data.len(),
            words: Vec::new(),
        };
        account.rebuild();
        if !data.is_empty() {
            account.data_bytes_mut().copy_from_slice(data);
        }
        account
    }

    fn with_address(&self, address: Address) -> Self {
        let data = self.data_bytes().to_vec();
        Self::new(address, self.owner, &data, self.writable, self.signer)
    }

    fn with_owner(&self, owner: Address) -> Self {
        let data = self.data_bytes().to_vec();
        Self::new(self.address, owner, &data, self.writable, self.signer)
    }

    fn with_writable(&self, writable: bool) -> Self {
        let data = self.data_bytes().to_vec();
        Self::new(self.address, self.owner, &data, writable, self.signer)
    }

    fn with_data_len(&self, len: usize) -> Self {
        let mut data = self.data_bytes().to_vec();
        data.resize(len, 0);
        Self::new(self.address, self.owner, &data, self.writable, self.signer)
    }

    fn data_len(&self) -> usize {
        self.data_len
    }

    fn view(&mut self) -> AccountView {
        let byte_len = self.allocated_len();
        let bytes = words_as_bytes_mut(&mut self.words, byte_len);
        // SAFETY: `words` holds a `RuntimeAccount` header followed by `data_len` bytes.
        unsafe { AccountView::new_unchecked(bytes.as_mut_ptr() as *mut RuntimeAccount) }
    }

    fn data_bytes(&self) -> &[u8] {
        let bytes = words_as_bytes(&self.words, self.allocated_len());
        &bytes[size_of::<RuntimeAccount>()..]
    }

    fn data_bytes_mut(&mut self) -> &mut [u8] {
        let byte_len = self.allocated_len();
        let header = size_of::<RuntimeAccount>();
        let bytes = words_as_bytes_mut(&mut self.words, byte_len);
        &mut bytes[header..]
    }

    fn rebuild(&mut self) {
        let byte_len = self.allocated_len();
        let word_len = byte_len.div_ceil(size_of::<u64>());
        self.words = vec![0u64; word_len];
        let address = self.address;
        let owner = self.owner;
        let writable = self.writable;
        let signer = self.signer;
        let data_len = self.data_len;
        let bytes = words_as_bytes_mut(&mut self.words, byte_len);
        // SAFETY: `bytes` holds a `RuntimeAccount` header followed by `data_len` bytes.
        unsafe {
            let raw = bytes.as_mut_ptr() as *mut RuntimeAccount;
            (*raw).borrow_state = NOT_BORROWED;
            (*raw).is_signer = u8::from(signer);
            (*raw).is_writable = u8::from(writable);
            (*raw).address = address;
            (*raw).owner = owner;
            (*raw).data_len = data_len as u64;
        }
    }

    fn allocated_len(&self) -> usize {
        size_of::<RuntimeAccount>() + self.data_len
    }
}

fn words_as_bytes(words: &[u64], byte_len: usize) -> &[u8] {
    // SAFETY: `words` is aligned for `u64` and `byte_len` fits in the allocation.
    unsafe { std::slice::from_raw_parts(words.as_ptr() as *const u8, byte_len) }
}

fn words_as_bytes_mut(words: &mut [u64], byte_len: usize) -> &mut [u8] {
    // SAFETY: `words` is aligned for `u64` and `byte_len` fits in the allocation.
    unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr() as *mut u8, byte_len) }
}

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { FUZZ_SEED } else { seed },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    fn next_u8(&mut self) -> u8 {
        self.next_u64() as u8
    }

    fn below(&mut self, limit: usize) -> usize {
        if limit == 0 {
            0
        } else {
            (self.next_u64() as usize) % limit
        }
    }

    fn fill(&mut self, out: &mut [u8]) {
        let mut index = 0;
        while index < out.len() {
            let next = self.next_u64().to_le_bytes();
            let mut byte = 0;
            while byte < next.len() && index < out.len() {
                out[index] = next[byte];
                index += 1;
                byte += 1;
            }
        }
    }
}

const _: () = assert!(TokenAccount::LEN == TOKEN_ACCOUNT_LEN);
