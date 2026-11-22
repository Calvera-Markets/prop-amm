//! Publish-price request layout.
//!
//! Spec §5 names the publication fields and leaves the packed layout out. This
//! module is the program's assignment: one `repr(C)` `Pod` struct, decoded
//! and encoded with `bytemuck`. Instruction bytes are not assumed to be
//! aligned, so decode uses an unaligned read.

use bytemuck::{Pod, Zeroable};
use core::mem::size_of;
use propamm_core::Fp48;

use crate::{error::PropammError, pool::pool_layout::pod};

/// Packed publish-request body length, excluding the instruction discriminator.
pub const PUBLISH_REQUEST_LEN: usize = size_of::<PublishRequest>();

/// Packed publish-price request. One `bytemuck` cast covers every field.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublishRequest {
    /// Price written as the published price below `LiveQuotes`, or as the live
    /// price from `LiveQuotes`.
    pub price: pod::Fp48,
    /// Inventory mark from the request. A negative mark is rejected later.
    pub inventory_mark: i64,
    /// Quote sequence. Must be strictly above the stored sequence.
    pub sequence: u64,
    /// Maximum quote age in slots.
    pub max_age: u64,
    /// Publication deadline in slots. The clock slot must be on or before this.
    pub deadline: u64,
    /// Scale coefficient.
    pub scale_coefficient: i64,
    /// Late scale.
    pub late_scale: i64,
}

// SAFETY: `PublishRequest` is `repr(C)`, every field is `Pod`, and the layout
// has no implicit padding.
unsafe impl Zeroable for PublishRequest {}
unsafe impl Pod for PublishRequest {}

impl PublishRequest {
    /// Publication price.
    pub const fn price(&self) -> Fp48 {
        self.price.0
    }
}

/// Decode a publish-request body with one `bytemuck` read.
pub fn decode_publish_request(body: &[u8]) -> Result<PublishRequest, PropammError> {
    if body.len() < PUBLISH_REQUEST_LEN {
        return Err(PropammError::InvalidPublishRequest);
    }
    match bytemuck::try_pod_read_unaligned(&body[..PUBLISH_REQUEST_LEN]) {
        Ok(request) => Ok(request),
        Err(_) => Err(PropammError::InvalidPublishRequest),
    }
}

/// Encode `request` into `out`. `out` must be at least [`PUBLISH_REQUEST_LEN`].
pub fn encode_publish_request(
    request: &PublishRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    if out.len() < PUBLISH_REQUEST_LEN {
        return Err(PropammError::InvalidPublishRequest);
    }
    out[..PUBLISH_REQUEST_LEN].copy_from_slice(bytemuck::bytes_of(request));
    Ok(())
}

const _: () = assert!(core::mem::align_of::<PublishRequest>() == 8);
const _: () = assert!(size_of::<PublishRequest>() == 64);
const _: () = assert!(core::mem::offset_of!(PublishRequest, price) == 0);
const _: () = assert!(core::mem::offset_of!(PublishRequest, inventory_mark) == 16);
const _: () = assert!(core::mem::offset_of!(PublishRequest, sequence) == 24);
const _: () = assert!(core::mem::offset_of!(PublishRequest, max_age) == 32);
const _: () = assert!(core::mem::offset_of!(PublishRequest, deadline) == 40);
const _: () = assert!(core::mem::offset_of!(PublishRequest, scale_coefficient) == 48);
const _: () = assert!(core::mem::offset_of!(PublishRequest, late_scale) == 56);

#[cfg(target_endian = "big")]
compile_error!("publish request layout assumes a little-endian target");

#[cfg(test)]
mod tests {
    use super::{
        decode_publish_request, encode_publish_request, PublishRequest, PUBLISH_REQUEST_LEN,
    };
    use crate::pool::pool_layout::pod;
    use propamm_core::{Fp48, FP48_ONE};

    fn sample_request() -> PublishRequest {
        PublishRequest {
            price: pod::Fp48(Fp48::new(2 * FP48_ONE)),
            inventory_mark: 1_000,
            sequence: 7,
            max_age: 20,
            deadline: 40,
            scale_coefficient: 3,
            late_scale: 4,
        }
    }

    #[test]
    fn publish_request_round_trips() {
        let request = sample_request();
        let mut encoded = [0u8; PUBLISH_REQUEST_LEN];
        encode_publish_request(&request, &mut encoded).expect("encode");
        let decoded = decode_publish_request(&encoded).expect("decode");
        assert_eq!(decoded, request);
    }

    #[test]
    fn publish_request_rejects_short_body() {
        let err = decode_publish_request(&[0u8; 8]).unwrap_err();
        assert_eq!(err, crate::error::PropammError::InvalidPublishRequest);
    }
}
