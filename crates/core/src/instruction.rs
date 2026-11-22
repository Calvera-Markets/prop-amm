//! One-byte instruction discriminators shared by the program and the client.
//!
//! Each implemented instruction has a distinct `u8`. Unknown bytes are rejected.

/// Program instruction selected by the first byte of instruction data.
#[repr(u8)]
#[derive(Debug, Eq, PartialEq)]
pub enum Instruction {
    /// Create a pool. Both landing forms share this discriminator.
    CreatePool = 0,
    /// Publish a price.
    PublishPrice = 1,
    /// Clear the stored quote sequence.
    ClearQuoteSequence = 2,
    /// Advance a pool from setup quotes to live quotes.
    AdvanceToLiveQuotes = 3,
    /// Replace the stored quote divisor.
    SetQuoteDivisor = 4,
    /// Short swap.
    ShortSwap = 5,
    /// Replace the stored base addend.
    SetBaseAddend = 6,
    /// Replace the stored ladder.
    SetLadder = 7,
    /// Replace the stored late scale.
    SetLateScale = 8,
    /// Replace the stored direction scales.
    SetDirectionScales = 9,
    /// Replace the stored curve bands.
    CommitCurve = 10,
    /// Replace the stored oracle bands.
    CommitOracle = 11,
    /// Withdraw inventory.
    Withdraw = 12,
    /// Deposit inventory.
    Deposit = 13,
}

impl Instruction {
    /// Every assigned discriminator, in numeric order.
    pub const ALL: [Instruction; 14] = [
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
    ];

    /// Encode this instruction as its one-byte discriminator.
    pub const fn as_u8(&self) -> u8 {
        match self {
            Self::CreatePool => 0,
            Self::PublishPrice => 1,
            Self::ClearQuoteSequence => 2,
            Self::AdvanceToLiveQuotes => 3,
            Self::SetQuoteDivisor => 4,
            Self::ShortSwap => 5,
            Self::SetBaseAddend => 6,
            Self::SetLadder => 7,
            Self::SetLateScale => 8,
            Self::SetDirectionScales => 9,
            Self::CommitCurve => 10,
            Self::CommitOracle => 11,
            Self::Withdraw => 12,
            Self::Deposit => 13,
        }
    }

    /// Decode a one-byte discriminator. Unknown values return `None`.
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::CreatePool),
            1 => Some(Self::PublishPrice),
            2 => Some(Self::ClearQuoteSequence),
            3 => Some(Self::AdvanceToLiveQuotes),
            4 => Some(Self::SetQuoteDivisor),
            5 => Some(Self::ShortSwap),
            6 => Some(Self::SetBaseAddend),
            7 => Some(Self::SetLadder),
            8 => Some(Self::SetLateScale),
            9 => Some(Self::SetDirectionScales),
            10 => Some(Self::CommitCurve),
            11 => Some(Self::CommitOracle),
            12 => Some(Self::Withdraw),
            13 => Some(Self::Deposit),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Instruction;

    #[test]
    fn instruction_discriminators_round_trip_and_are_unique() {
        let mut i = 0;
        while i < Instruction::ALL.len() {
            let instruction = &Instruction::ALL[i];
            assert_eq!(
                Instruction::from_u8(instruction.as_u8()).as_ref(),
                Some(instruction)
            );
            let mut j = i + 1;
            while j < Instruction::ALL.len() {
                assert_ne!(Instruction::ALL[i].as_u8(), Instruction::ALL[j].as_u8());
                j += 1;
            }
            i += 1;
        }
        assert_eq!(Instruction::from_u8(14), None);
        assert_eq!(Instruction::from_u8(255), None);
    }
}
