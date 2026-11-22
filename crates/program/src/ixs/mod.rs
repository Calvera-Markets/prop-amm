//! Instruction handlers.
//!
//! Each instruction owns its account order, its request layout, and the
//! function that applies that request to the pool.

pub(crate) mod commit;
pub(crate) mod create;
pub(crate) mod inventory;
pub(crate) mod publish;
pub(crate) mod setup;
pub(crate) mod swap;
