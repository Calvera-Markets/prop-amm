//! Shared assertions for builder tests.

use crate::account::{AccountMeta, ClientInstruction};
use crate::address::Address;

pub(crate) fn assert_body(instruction: &ClientInstruction, discriminator: u8, body: &[u8]) {
    assert_eq!(instruction.data.len(), 1 + body.len());
    assert_eq!(instruction.data[0], discriminator);
    assert_eq!(&instruction.data[1..], body);
}

pub(crate) fn assert_account(
    meta: &AccountMeta,
    address: &Address,
    is_signer: bool,
    is_writable: bool,
) {
    assert_eq!(&meta.address, address);
    assert_eq!(meta.is_signer, is_signer);
    assert_eq!(meta.is_writable, is_writable);
}

pub(crate) fn pod_address(address: &Address) -> program::pod::Address {
    program::pod::Address(program::Address::new_from_array(*address.as_bytes()))
}
