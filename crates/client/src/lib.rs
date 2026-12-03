//! Off-chain propAMM client.
//!
//! Builds the core instructions, derives the pool and vault addresses, and
//! simulates a short-swap quote by calling `core` with the inputs the
//! program passes on chain. Instruction and account discriminators are
//! re-exported from `core` so the client and the program share one
//! assignment.

mod account;
mod address;
mod error;
mod ix;
mod pda;
mod quote;
mod wire;

#[cfg(test)]
mod test_util;

pub use account::{AccountMeta, ClientInstruction, SignerPoolAccounts};
pub use address::Address;
pub use error::{ClientError, SimulationError};
pub use ix::{
    build_advance_to_live_quotes, build_clear_quote_sequence, build_commit_curve,
    build_commit_oracle, build_create_pool, build_deposit, build_publish_price,
    build_set_base_addend, build_set_direction_scales, build_set_ladder, build_set_late_scale,
    build_set_quote_divisor, build_short_swap, build_withdraw, AdvanceAccounts, CommitAccounts,
    CommitVaults, CreateLanding, CreatePoolAccounts, CreatePoolRequest, DepositAccounts,
    PublishAccounts, PublishPriceRequest, ShortSwapAccounts, WithdrawAccounts, WithdrawRequest,
    ADVANCE_ACCOUNTS, CLEAR_ACCOUNTS, COMMIT_ACCOUNTS, COMMIT_ACCOUNTS_WITH_VAULTS,
    CREATE_LIVE_ACCOUNTS, CREATE_SETUP_ACCOUNTS, DEPOSIT_ACCOUNTS, PUBLISH_ACCOUNTS,
    SETUP_WRITE_ACCOUNTS, SHORT_SWAP_ACCOUNTS, WITHDRAW_ACCOUNTS,
};
pub use pda::{derive_pool_address, derive_vault_address, DerivedAddress};
pub use propamm_core::crate_name as core_crate_name;
pub use propamm_core::{
    AccountDiscriminator, CoreError, CurveBand, Direction, DivisorPair, Fp48, Instruction,
    LadderPair, OptionalRulesResult, OracleBand, PoolPhase, QuoteInput, QuotePoolFields,
    LADDER_PAIR_COUNT, POOL_ACCOUNT_LEN, POOL_SEED,
};
pub use quote::{
    quote_input, simulate_quote, simulate_short_swap, ShortSwapSimulation, SimulatedQuote,
};

#[cfg(test)]
mod tests {
    use super::{
        build_create_pool, build_publish_price, build_short_swap, derive_pool_address,
        derive_vault_address, CreateLanding, CreatePoolAccounts, CreatePoolRequest, Direction,
        Fp48, Instruction, PublishAccounts, PublishPriceRequest, ShortSwapAccounts,
        CREATE_LIVE_ACCOUNTS, CREATE_SETUP_ACCOUNTS, PUBLISH_ACCOUNTS, SHORT_SWAP_ACCOUNTS,
    };
    use propamm_core::{
        CurveBand, DivisorPair, LadderPair, OracleBand, CURVE_BAND_COUNT, FP48_ONE,
        LADDER_PAIR_COUNT, ORACLE_BAND_COUNT,
    };

    fn address(byte: u8) -> super::Address {
        super::Address::new([byte; 32])
    }

    fn request(landing: CreateLanding) -> CreatePoolRequest {
        let curve = CurveBand {
            coefficient: Fp48::ZERO,
            low_edge: -10,
            high_edge: 10,
            mode: 1,
            _pad: [0; 7],
        };
        let oracle = OracleBand {
            coefficient: Fp48::ZERO,
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 100,
            mode: 1,
            _pad: [0; 7],
        };
        CreatePoolRequest {
            landing,
            fallback: address(1),
            mint_a: address(2),
            mint_b: address(3),
            inventory_mark: 0,
            published_price: Fp48::new(2 * FP48_ONE),
            live_price: Fp48::ZERO,
            quote_sequence: 1,
            max_age: 20,
            quote_slot: 5,
            base_addend: 0,
            scale_coefficient: 1_000,
            late_scale: 0,
            quote_divisor: 0,
            direction_scale_0: 0,
            direction_scale_1: 0,
            divisors: DivisorPair {
                first: 1,
                second: 1,
            },
            curve: [curve; CURVE_BAND_COUNT],
            oracle: [oracle; ORACLE_BAND_COUNT],
            ladder: [LadderPair { key: 0, value: 0 }; LADDER_PAIR_COUNT],
            curve_threshold: 0,
        }
    }

    #[test]
    fn depends_on_propamm_core() {
        assert_eq!(super::core_crate_name(), "core");
    }

    #[test]
    fn client_shares_program_discriminators() {
        assert_eq!(Instruction::CreatePool.as_u8(), 0);
        assert_eq!(Instruction::from_u8(5), Some(Instruction::ShortSwap));
        assert_eq!(super::AccountDiscriminator::Pool.as_u8(), 1);
        assert_eq!(super::AccountDiscriminator::ALL.len(), 1);
    }

    #[test]
    fn client_builds_create_publish_swap() {
        let program_id = address(9);
        let fallback = address(1);
        let mint_a = address(2);
        let mint_b = address(3);
        let token_a = address(7);
        let token_b = address(8);
        let pool = derive_pool_address(&program_id, &fallback, &mint_b, &mint_a).expect("pool");
        let vault_a =
            derive_vault_address(&program_id, &pool.address, &token_a, &mint_a).expect("vault A");
        let vault_b =
            derive_vault_address(&program_id, &pool.address, &token_b, &mint_b).expect("vault B");

        let setup = build_create_pool(
            program_id.clone(),
            CreatePoolAccounts {
                admin: address(6),
                pool: pool.address.clone(),
                vault_a: vault_a.address.clone(),
                vault_b: vault_b.address.clone(),
                mint_a: mint_a.clone(),
                mint_b: mint_b.clone(),
                token_program_a: token_a.clone(),
                token_program_b: token_b.clone(),
                system_program: address(10),
                clock: None,
            },
            &request(CreateLanding::Setup),
        )
        .expect("setup create");
        assert_eq!(setup.data[0], Instruction::CreatePool.as_u8());
        assert_eq!(setup.data[1], 0);
        assert_eq!(setup.accounts.len(), CREATE_SETUP_ACCOUNTS);
        assert_eq!(setup.accounts[0].address, address(6));
        assert!(setup.accounts[0].is_signer && setup.accounts[0].is_writable);
        assert_eq!(setup.accounts[1].address, pool.address);
        assert!(setup.accounts[1].is_writable);
        assert_eq!(setup.accounts[2].address, vault_a.address);
        assert_eq!(setup.accounts[3].address, vault_b.address);
        assert_eq!(setup.accounts[8].address, address(10));

        let live = build_create_pool(
            program_id.clone(),
            CreatePoolAccounts {
                admin: address(6),
                pool: pool.address.clone(),
                vault_a: vault_a.address.clone(),
                vault_b: vault_b.address.clone(),
                mint_a: mint_a.clone(),
                mint_b: mint_b.clone(),
                token_program_a: token_a.clone(),
                token_program_b: token_b.clone(),
                system_program: address(10),
                clock: Some(address(11)),
            },
            &request(CreateLanding::Live),
        )
        .expect("live create");
        assert_eq!(live.data[0], Instruction::CreatePool.as_u8());
        assert_eq!(live.data[1], 1);
        assert_eq!(live.accounts.len(), CREATE_LIVE_ACCOUNTS);
        assert_eq!(live.accounts[9].address, address(11));
        assert!(!live.accounts[9].is_writable);

        let price = Fp48::new(2 * FP48_ONE);
        let publish = build_publish_price(
            program_id.clone(),
            PublishAccounts {
                authority: fallback.clone(),
                pool: pool.address.clone(),
                clock: address(11),
            },
            &PublishPriceRequest {
                price,
                inventory_mark: 1_000,
                sequence: 2,
                max_age: 20,
                deadline: 40,
                scale_coefficient: 1_000,
                late_scale: 0,
            },
        );
        assert_eq!(publish.data[0], Instruction::PublishPrice.as_u8());
        assert_eq!(publish.accounts.len(), PUBLISH_ACCOUNTS);
        assert_eq!(publish.accounts[0].address, fallback);
        assert!(publish.accounts[0].is_signer && !publish.accounts[0].is_writable);
        assert_eq!(publish.accounts[1].address, pool.address);
        assert!(publish.accounts[1].is_writable && !publish.accounts[1].is_signer);
        assert_eq!(publish.accounts[2].address, address(11));
        assert_eq!(&publish.data[1..17], &price.raw().to_le_bytes());

        let swap = build_short_swap(
            program_id.clone(),
            ShortSwapAccounts {
                user: address(12),
                pool: pool.address.clone(),
                vault_a: vault_a.address.clone(),
                vault_b: vault_b.address,
                user_token_a: address(13),
                user_token_b: address(14),
                mint_a,
                mint_b,
                token_program_a: token_a,
                token_program_b: token_b,
                clock: address(11),
                instructions: address(15),
                last_restart: address(16),
                source_authority: address(17),
            },
            1_000,
            &Direction::Zero,
        );
        assert_eq!(swap.program_id, program_id);
        assert_eq!(swap.data[0], Instruction::ShortSwap.as_u8());
        assert_eq!(swap.accounts.len(), SHORT_SWAP_ACCOUNTS);
        assert_eq!(swap.accounts[0].address, address(12));
        assert!(!swap.accounts[0].is_signer);
        assert_eq!(swap.accounts[1].address, pool.address);
        assert!(swap.accounts[1].is_writable);
        assert_eq!(swap.accounts[2].address, vault_a.address);
        assert!(swap.accounts[2].is_writable);
        assert_eq!(swap.accounts[10].address, address(11));
        assert_eq!(swap.accounts[11].address, address(15));
        assert_eq!(swap.accounts[12].address, address(16));
        assert_eq!(swap.accounts[13].address, address(17));
        assert!(swap.accounts[13].is_signer && !swap.accounts[13].is_writable);
        assert_eq!(&swap.data[1..9], &1_000u64.to_le_bytes());
        assert_eq!(swap.data[9], 0);
    }
}
