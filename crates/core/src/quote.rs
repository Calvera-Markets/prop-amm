//! Quote input and output structs.
//!
//! `QuoteInput` carries every spec §10 quote input, including pool fields the
//! quote reads and the extension-produced adjusters. The ladder is borrowed
//! from the stored pool pairs. [`crate::quote_pipeline`] prices the input
//! through the spec §10 pipeline and returns the amount before finish.
//!
//! # Neutral values for core builds
//!
//! Core program paths pass these values. Extensions replace a value; they do
//! not change the quote math. Quote age is not an extension input: the program
//! always computes it from the clock.
//!
//! | Quote input | Value in core builds |
//! | --- | --- |
//! | Table adjust | `0` |
//! | Program-header scan hit | `false` |
//! | Side pair | `0` with the pair flag clear |
//! | Trailing scale | `0` |
//! | Liquidity scale | `1_000` |
//! | Rules result | priced output unchanged ([`OptionalRulesResult::Absent`]) |
//! | Quote age | computed from the clock |
//!
//! Program-header scan hit `false` is the owner-confirmed conservative stand-in:
//! the base addend applies, and below `DirectionScalesSet` the direction scale
//! applies. Trailing scale stays `0`.

use crate::constants::{CURVE_BAND_LEN, LADDER_PAIR_LEN, ORACLE_BAND_LEN};
use crate::error::CoreError;
use crate::math::Fp48;

/// Swap direction. Spec §10: `0` pays mint B and receives mint A; `1` is the reverse.
#[derive(Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Direction {
    /// User pays mint B; vault A pays mint A.
    Zero = 0,
    /// User pays mint A; vault B pays mint B.
    One = 1,
}

/// Pool phase. Spec §6 packed values. The quote selects published vs live price
/// from this value and decides when the direction-scale add always runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub enum PoolPhase {
    /// Create landed here. Setup fields are already stored.
    Created = 0,
    /// Direction-scale write moved `Created` here.
    DirectionScalesSet = 1,
    /// Live price, live-slot age, and the fast-path clock apply from here.
    LiveQuotes = 2,
}

impl PoolPhase {
    /// Decode a stored phase. Unknown values return [`CoreError::InvalidPoolPhase`].
    pub const fn from_u64(value: u64) -> Result<Self, CoreError> {
        match value {
            0 => Ok(Self::Created),
            1 => Ok(Self::DirectionScalesSet),
            2 => Ok(Self::LiveQuotes),
            _ => Err(CoreError::InvalidPoolPhase),
        }
    }

    /// Encode this phase as its stored value.
    pub const fn as_u64(&self) -> u64 {
        match self {
            Self::Created => 0,
            Self::DirectionScalesSet => 1,
            Self::LiveQuotes => 2,
        }
    }
}

/// One curve band. Spec §4 / §8: coefficient, signed edges, mode `0`–`3`.
///
/// The on-disk band is this same 40-byte layout, including the seven padding
/// bytes after `mode`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurveBand {
    /// Curve coefficient. Zero or positive `fp48`.
    pub coefficient: Fp48,
    /// Signed low edge, mint B units.
    pub low_edge: i64,
    /// Signed high edge, mint B units.
    pub high_edge: i64,
    /// Curve shaping mode `0` through `3`. The mode chooses how the raw
    /// curve quotient grows before it enters the quote total.
    pub mode: u8,
    /// Padding to the 40-byte band stride.
    pub _pad: [u8; 7],
}

/// One oracle band. Spec §4 / §8.
///
/// The on-disk band is this same 72-byte layout, including the seven padding
/// bytes after `mode`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OracleBand {
    /// Oracle coefficient. Zero or positive `fp48`.
    pub coefficient: Fp48,
    /// Subtraction in the units of the oracle quotient (`fp48`).
    pub subtraction: Fp48,
    /// Addition in the same units as the oracle value (`fp48`).
    pub addition: Fp48,
    /// Unsigned low bound, mint A units.
    pub low_bound: u64,
    /// Unsigned high bound, mint A units.
    pub high_bound: u64,
    /// Oracle shaping mode `0` through `3`. The mode chooses how the oracle
    /// remainder grows before it enters the quote total.
    pub mode: u8,
    /// Padding to the 72-byte band stride.
    pub _pad: [u8; 7],
}

/// Positive integer pair the curve and the oracle divide by. Spec §4 / §8:
/// both quotes use both halves.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DivisorPair {
    /// First divisor half.
    pub first: i64,
    /// Second divisor half.
    pub second: i64,
}

/// One ladder key/value pair. Spec §6: ten pairs, keys `0` through `50_000`.
///
/// The on-disk pair is this same 16-byte layout, so the quote can borrow the
/// stored pairs in place.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LadderPair {
    /// Lookup key.
    pub key: u64,
    /// Stored ladder value.
    pub value: i64,
}

/// Pool fields the quote reads in place. Spec §4 and §10.
///
/// The ladder stays on the pool account and is borrowed by the quote.
#[repr(C)]
#[derive(Debug, Eq, PartialEq)]
pub struct QuotePoolFields {
    /// Phase. Selects published vs live price and direction-scale application.
    pub phase: PoolPhase,
    /// Published price. Read while phase is below [`PoolPhase::LiveQuotes`].
    pub published_price: Fp48,
    /// Live price. Read from [`PoolPhase::LiveQuotes`].
    pub live_price: Fp48,
    /// Inventory mark, mint B units, zero or positive. Subtracted from vault B.
    pub inventory_mark: u64,
    /// Curve threshold word. Zero turns the tangent path off. A nonzero word
    /// turns it on when at least one absolute mark-adjusted distance is
    /// strictly above this word.
    pub curve_threshold: u64,
    /// Three curve bands.
    pub curve_bands: [CurveBand; 3],
    /// Three oracle bands.
    pub oracle_bands: [OracleBand; 3],
    /// Band divisor pair.
    pub divisors: DivisorPair,
    /// Base addend. The quote adds `base_addend & 0xffff` when the scan hit is false.
    pub base_addend: u64,
    /// Scale coefficient stored on the pool. Finish uses `1_000`.
    pub scale_coefficient: i64,
    /// Late scale, thousandths of a basis point. Added when table adjust is positive.
    pub late_scale: i64,
    /// Packed quote divisor. The bump uses the low half; the high half is the
    /// toxic-flow keep contribution computed on the program side.
    pub quote_divisor: u64,
    /// Direction scale for direction `0`. A stored `0` adds nothing.
    pub direction_scale_0: i64,
    /// Direction scale for direction `1`. A stored `0` adds nothing.
    pub direction_scale_1: i64,
}

/// Optional rules-callback result. Spec §10: a present rules record runs after
/// the price conversion and before finish. Core builds pass [`Self::Absent`],
/// which leaves the priced output unchanged.
#[derive(Debug, Eq, PartialEq)]
pub enum OptionalRulesResult {
    /// No rules record. Finish uses the priced amount.
    Absent,
    /// Amount the callback returned. The quote fails if it exceeds the priced amount.
    Present(u64),
}

/// Quote input. Every spec §10 input is a field here.
///
/// The toxic-flow table and lookup key stay on the program side (spec §2). The
/// program computes [`Self::table_adjust`] and [`Self::program_header_scan_hit`]
/// and passes those results in. Core builds pass the neutral values documented
/// on this module. The ladder is a borrow of the stored pool pairs.
#[repr(C)]
#[derive(Debug, Eq, PartialEq)]
pub struct QuoteInput<'a> {
    /// Input amount in token units of the token the user pays. Unsigned.
    /// The quote fails if this exceeds the signed 64-bit maximum.
    pub amount_in: u64,
    /// Swap direction.
    pub direction: Direction,
    /// Vault A balance, mint A token units.
    pub vault_a: u64,
    /// Vault B balance, mint B token units.
    pub vault_b: u64,
    /// Pool fields the quote reads.
    pub pool: QuotePoolFields,
    /// Stored ladder pairs, borrowed in place.
    pub ladder: &'a [LadderPair; 10],
    /// Table adjust, `fp48`. Points divided by `1_000`.
    pub table_adjust: Fp48,
    /// Program-header scan hit. A miss adds the base addend.
    pub program_header_scan_hit: bool,
    /// Side pair, already converted to `fp48` by the swap.
    pub side_pair: Fp48,
    /// Pair flag. Clear adds the pair; set multiplies the total by `1 - pair`.
    pub pair_flag: bool,
    /// Quote age in slots, computed from the clock.
    pub quote_age: u64,
    /// Trailing scale, basis points, added at ×1.
    pub trailing_scale: i64,
    /// Liquidity scale multiplier. Non-exact-in swaps pass `1_000`.
    pub liquidity_scale: u64,
    /// Optional rules result.
    pub rules_result: OptionalRulesResult,
}

const _: () = assert!(core::mem::size_of::<CurveBand>() == CURVE_BAND_LEN);
const _: () = assert!(core::mem::size_of::<OracleBand>() == ORACLE_BAND_LEN);
const _: () = assert!(core::mem::size_of::<LadderPair>() == LADDER_PAIR_LEN);
const _: () = assert!(core::mem::align_of::<Fp48>() == 8);

/// Frozen quote output. Spec §10: the amount the vault pays, in token units.
#[repr(C)]
#[derive(Debug, Eq, PartialEq)]
pub struct QuoteOutput {
    /// Token units of the token the vault pays. Unsigned 64-bit.
    pub amount_out: u64,
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::math::Fp48;

    fn sample_curve_band() -> CurveBand {
        CurveBand {
            coefficient: Fp48::new(1),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 3,
            _pad: [0; 7],
        }
    }

    fn sample_oracle_band() -> OracleBand {
        OracleBand {
            coefficient: Fp48::new(1),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 0,
            _pad: [0; 7],
        }
    }

    fn sample_ladder() -> [LadderPair; 10] {
        [LadderPair { key: 0, value: 0 }; 10]
    }

    fn sample_pool() -> QuotePoolFields {
        QuotePoolFields {
            phase: PoolPhase::Created,
            published_price: Fp48::new(2 << 48),
            live_price: Fp48::ZERO,
            inventory_mark: 1_000_000,
            curve_threshold: 0,
            curve_bands: [sample_curve_band(); 3],
            oracle_bands: [sample_oracle_band(); 3],
            divisors: DivisorPair {
                first: 1,
                second: 1,
            },
            base_addend: 0,
            scale_coefficient: 1_000,
            late_scale: 0,
            quote_divisor: 0,
            direction_scale_0: 0,
            direction_scale_1: 0,
        }
    }

    fn sample_input(ladder: &[LadderPair; 10]) -> QuoteInput<'_> {
        QuoteInput {
            amount_in: 1_000_000,
            direction: Direction::Zero,
            vault_a: 20_000_000,
            vault_b: 5_000_000,
            pool: sample_pool(),
            ladder,
            table_adjust: Fp48::new(0),
            program_header_scan_hit: false,
            side_pair: Fp48::new(0),
            pair_flag: false,
            quote_age: 4,
            trailing_scale: 0,
            liquidity_scale: 1_000,
            rules_result: OptionalRulesResult::Absent,
        }
    }

    /// Exhaustive destructure: adding or removing a field fails to compile.
    fn destructure_quote_input(input: QuoteInput<'_>) {
        let QuoteInput {
            amount_in,
            direction,
            vault_a,
            vault_b,
            pool,
            ladder,
            table_adjust,
            program_header_scan_hit,
            side_pair,
            pair_flag,
            quote_age,
            trailing_scale,
            liquidity_scale,
            rules_result,
        } = input;
        let LadderPair { key, value } = ladder[0];
        let _ = (
            amount_in,
            direction,
            vault_a,
            vault_b,
            table_adjust,
            program_header_scan_hit,
            side_pair,
            pair_flag,
            quote_age,
            trailing_scale,
            liquidity_scale,
            rules_result,
            key,
            value,
        );
        destructure_pool(pool);
    }

    fn destructure_pool(pool: QuotePoolFields) {
        let QuotePoolFields {
            phase,
            published_price,
            live_price,
            inventory_mark,
            curve_threshold,
            curve_bands,
            oracle_bands,
            divisors,
            base_addend,
            scale_coefficient,
            late_scale,
            quote_divisor,
            direction_scale_0,
            direction_scale_1,
        } = pool;
        let CurveBand {
            coefficient,
            low_edge,
            high_edge,
            mode,
            _pad,
        } = curve_bands[0];
        let OracleBand {
            coefficient: oracle_coefficient,
            subtraction,
            addition,
            low_bound,
            high_bound,
            mode: oracle_mode,
            _pad: oracle_pad,
        } = oracle_bands[0];
        let DivisorPair { first, second } = divisors;
        let _ = (
            phase,
            published_price,
            live_price,
            inventory_mark,
            curve_threshold,
            coefficient,
            low_edge,
            high_edge,
            mode,
            _pad,
            oracle_coefficient,
            subtraction,
            addition,
            low_bound,
            high_bound,
            oracle_mode,
            oracle_pad,
            first,
            second,
            base_addend,
            scale_coefficient,
            late_scale,
            quote_divisor,
            direction_scale_0,
            direction_scale_1,
        );
    }

    fn crate_sources() -> [(&'static str, &'static str); 15] {
        [
            ("lib.rs", include_str!("lib.rs")),
            ("quote.rs", include_str!("quote.rs")),
            ("pipeline.rs", include_str!("pipeline.rs")),
            ("finish.rs", include_str!("finish.rs")),
            ("accept.rs", include_str!("accept.rs")),
            ("math/mod.rs", include_str!("math/mod.rs")),
            ("math/fp48.rs", include_str!("math/fp48.rs")),
            ("math/ladder.rs", include_str!("math/ladder.rs")),
            ("math/mode.rs", include_str!("math/mode.rs")),
            ("math/curve.rs", include_str!("math/curve.rs")),
            ("math/oracle.rs", include_str!("math/oracle.rs")),
            ("discriminator.rs", include_str!("discriminator.rs")),
            ("instruction.rs", include_str!("instruction.rs")),
            ("constants.rs", include_str!("constants.rs")),
            ("error.rs", include_str!("error.rs")),
        ]
    }

    fn strip_cfg_test_modules(text: &str) -> std::string::String {
        let marker = "#[cfg(test)]";
        let mut out = std::string::String::new();
        let mut rest = text;
        while let Some(start) = rest.find(marker) {
            out.push_str(&rest[..start]);
            let after = &rest[start + marker.len()..];
            if let Some(mod_at) = after.find("mod ") {
                let from_mod = &after[mod_at..];
                if let Some(brace) = from_mod.find('{') {
                    let mut depth = 0;
                    let bytes = from_mod.as_bytes();
                    let mut i = brace;
                    while i < bytes.len() {
                        match bytes[i] {
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    i += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                    rest = &from_mod[i..];
                    continue;
                }
            }
            rest = after;
        }
        out.push_str(rest);
        out
    }

    #[test]
    fn quote_input_contains_every_spec_field() {
        let ladder = sample_ladder();
        let input = sample_input(&ladder);
        assert_eq!(input.amount_in, 1_000_000);
        assert_eq!(input.direction, Direction::Zero);
        assert_eq!(input.vault_a, 20_000_000);
        assert_eq!(input.vault_b, 5_000_000);
        assert_eq!(input.pool.curve_bands.len(), 3);
        assert_eq!(input.pool.oracle_bands.len(), 3);
        assert_eq!(input.ladder.len(), 10);
        assert_eq!(input.quote_age, 4);

        destructure_quote_input(input);

        let QuoteOutput { amount_out } = QuoteOutput {
            amount_out: 2_000_000,
        };
        assert_eq!(amount_out, 2_000_000);
    }

    #[test]
    fn neutral_values_documented() {
        let ladder = sample_ladder();
        let input = QuoteInput {
            amount_in: 1_000_000,
            direction: Direction::Zero,
            vault_a: 20_000_000,
            vault_b: 5_000_000,
            pool: sample_pool(),
            ladder: &ladder,
            table_adjust: Fp48::new(0),
            program_header_scan_hit: false,
            side_pair: Fp48::new(0),
            pair_flag: false,
            quote_age: 17,
            trailing_scale: 0,
            liquidity_scale: 1_000,
            rules_result: OptionalRulesResult::Absent,
        };

        assert_eq!(input.table_adjust, Fp48::new(0));
        assert!(!input.program_header_scan_hit);
        assert_eq!(input.side_pair, Fp48::new(0));
        assert!(!input.pair_flag);
        assert_eq!(input.trailing_scale, 0);
        assert_eq!(input.liquidity_scale, 1_000);
        assert_eq!(input.rules_result, OptionalRulesResult::Absent);
        assert_eq!(input.quote_age, 17);

        let source = include_str!("quote.rs");
        for needle in [
            "Neutral values for core builds",
            "| Table adjust | `0` |",
            "| Program-header scan hit | `false` |",
            "| Side pair | `0` with the pair flag clear |",
            "| Trailing scale | `0` |",
            "| Liquidity scale | `1_000` |",
            "OptionalRulesResult::Absent",
            "computed from the clock",
            "Program-header scan hit `false`",
        ] {
            assert!(
                source.contains(needle),
                "neutral-value documentation missing {needle:?}"
            );
        }
    }

    #[test]
    fn structs_have_no_solana_types() {
        const FORBIDDEN: &[&str] = &[
            "solana",
            "pinocchio",
            "Pubkey",
            "AccountInfo",
            "AccountView",
            "AccountMeta",
            "solana_program",
            "solana_pubkey",
        ];

        for (path, text) in crate_sources() {
            let production = strip_cfg_test_modules(text);
            for needle in FORBIDDEN {
                assert!(
                    !production.contains(needle),
                    "{path} production source contains Solana/Pinocchio type {needle}"
                );
            }
        }

        // The frozen structs themselves are plain integers, bools, arrays, and
        // crate-local enums. Constructing them needs no Solana crate.
        let ladder = sample_ladder();
        let _input = sample_input(&ladder);
        let _output = QuoteOutput { amount_out: 0 };
        let manifest = include_str!("../Cargo.toml");
        assert!(
            !manifest.contains("[dependencies]"),
            "core must not declare dependencies"
        );
        assert!(!manifest.contains("solana"));
        assert!(!manifest.contains("pinocchio"));
    }
}
