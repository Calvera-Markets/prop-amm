//! Withdraw and deposit request layouts.
//!
//! Spec §5 names the inventory fields and leaves the packed layout out. This
//! module is the program's assignment: one `repr(C)` `Pod` struct per request,
//! decoded and encoded with `bytemuck`. Instruction bytes are not assumed to
//! be aligned, so decode uses an unaligned read.

use bytemuck::{Pod, Zeroable};
use core::mem::{align_of, size_of};

use crate::error::PropammError;

/// Packed withdraw-request body length, excluding the instruction discriminator.
pub const WITHDRAW_REQUEST_LEN: usize = size_of::<WithdrawRequest>();

/// Packed deposit-request body length, excluding the instruction discriminator.
pub const DEPOSIT_REQUEST_LEN: usize = size_of::<DepositRequest>();

/// Packed withdraw request. One `bytemuck` cast covers every field.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WithdrawRequest {
    /// Amount withdrawn from vault A. Zero skips that vault.
    pub amount_a: u64,
    /// Amount withdrawn from vault B. Zero skips that vault.
    pub amount_b: u64,
    /// Inventory mark stamped after the transfers. A negative mark is rejected.
    pub inventory_mark: i64,
}

/// Packed deposit request. One `bytemuck` cast covers every field.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DepositRequest {
    /// Amount deposited into the named vault. Zero skips the transfer.
    pub amount: u64,
}

// SAFETY: these request structs are `repr(C)`, every field is `Pod`, and the
// layouts have no implicit padding.
unsafe impl Zeroable for WithdrawRequest {}
unsafe impl Pod for WithdrawRequest {}
unsafe impl Zeroable for DepositRequest {}
unsafe impl Pod for DepositRequest {}

/// Decode a withdraw-request body with one `bytemuck` read.
pub fn decode_withdraw_request(body: &[u8]) -> Result<WithdrawRequest, PropammError> {
    if body.len() < WITHDRAW_REQUEST_LEN {
        return Err(PropammError::InvalidWithdrawRequest);
    }
    match bytemuck::try_pod_read_unaligned(&body[..WITHDRAW_REQUEST_LEN]) {
        Ok(request) => Ok(request),
        Err(_) => Err(PropammError::InvalidWithdrawRequest),
    }
}

/// Encode `request` into `out`. `out` must be at least [`WITHDRAW_REQUEST_LEN`].
pub fn encode_withdraw_request(
    request: &WithdrawRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    if out.len() < WITHDRAW_REQUEST_LEN {
        return Err(PropammError::InvalidWithdrawRequest);
    }
    out[..WITHDRAW_REQUEST_LEN].copy_from_slice(bytemuck::bytes_of(request));
    Ok(())
}

/// Decode a deposit-request body with one `bytemuck` read.
pub fn decode_deposit_request(body: &[u8]) -> Result<DepositRequest, PropammError> {
    if body.len() < DEPOSIT_REQUEST_LEN {
        return Err(PropammError::InvalidDepositRequest);
    }
    match bytemuck::try_pod_read_unaligned(&body[..DEPOSIT_REQUEST_LEN]) {
        Ok(request) => Ok(request),
        Err(_) => Err(PropammError::InvalidDepositRequest),
    }
}

/// Encode `request` into `out`. `out` must be at least [`DEPOSIT_REQUEST_LEN`].
pub fn encode_deposit_request(
    request: &DepositRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    if out.len() < DEPOSIT_REQUEST_LEN {
        return Err(PropammError::InvalidDepositRequest);
    }
    out[..DEPOSIT_REQUEST_LEN].copy_from_slice(bytemuck::bytes_of(request));
    Ok(())
}

const _: () = assert!(align_of::<WithdrawRequest>() == 8);
const _: () = assert!(size_of::<WithdrawRequest>() == 24);
const _: () = assert!(core::mem::offset_of!(WithdrawRequest, amount_a) == 0);
const _: () = assert!(core::mem::offset_of!(WithdrawRequest, amount_b) == 8);
const _: () = assert!(core::mem::offset_of!(WithdrawRequest, inventory_mark) == 16);
const _: () = assert!(align_of::<DepositRequest>() == 8);
const _: () = assert!(size_of::<DepositRequest>() == 8);
const _: () = assert!(core::mem::offset_of!(DepositRequest, amount) == 0);

#[cfg(target_endian = "big")]
compile_error!("inventory request layouts assume a little-endian target");

#[cfg(test)]
mod tests {
    use super::{
        decode_deposit_request, decode_withdraw_request, encode_deposit_request,
        encode_withdraw_request, DepositRequest, WithdrawRequest, DEPOSIT_REQUEST_LEN,
        WITHDRAW_REQUEST_LEN,
    };

    #[test]
    fn withdraw_request_round_trips() {
        let request = WithdrawRequest {
            amount_a: 11,
            amount_b: 22,
            inventory_mark: 33,
        };
        let mut encoded = [0u8; WITHDRAW_REQUEST_LEN];
        encode_withdraw_request(&request, &mut encoded).expect("encode");
        let decoded = decode_withdraw_request(&encoded).expect("decode");
        assert_eq!(decoded, request);
    }

    #[test]
    fn withdraw_request_rejects_short_body() {
        let err = decode_withdraw_request(&[0u8; 8]).unwrap_err();
        assert_eq!(err, crate::error::PropammError::InvalidWithdrawRequest);
    }

    #[test]
    fn deposit_request_round_trips() {
        let request = DepositRequest { amount: 44 };
        let mut encoded = [0u8; DEPOSIT_REQUEST_LEN];
        encode_deposit_request(&request, &mut encoded).expect("encode");
        let decoded = decode_deposit_request(&encoded).expect("decode");
        assert_eq!(decoded, request);
    }

    #[test]
    fn deposit_request_rejects_short_body() {
        let err = decode_deposit_request(&[0u8; 4]).unwrap_err();
        assert_eq!(err, crate::error::PropammError::InvalidDepositRequest);
    }
}
