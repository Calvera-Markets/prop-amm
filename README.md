# propAMM

Private market maker on Solana. This repository holds the program and the verified quote SDK.

## Workspace

| Path | Crate | Role |
| --- | --- | --- |
| [`crates/core`](crates/core) | `core` | `no_std` quote SDK. No `alloc`, no `unsafe`, no external dependencies. |
| [`crates/program`](crates/program) | `program` | On-chain program. Depends on `core` and pinned Pinocchio 0.10 crates (`pinocchio = "=0.10.2"`, `pinocchio-token = "=0.5.0"`, `pinocchio-token-2022 = "=0.2.0"`). Native entrypoint, typed errors, and `u8` account discriminators. |
| [`crates/client`](crates/client) | `client` | Off-chain client. Depends on `core`. |
| [`crates/reference`](crates/reference) | `reference` | Test-only exact-rational oracle. Never shipped. |
| [`crates/harness`](crates/harness) | `harness` | Test-only Mollusk harness. Loads the SBF program, funds fixtures, and submits instructions. |
| [`verification/`](verification/README.md) | — | Aeneas Lean 4 project. CORE-05 pins Charon, Aeneas, and Lean and extracts the toy `fp48_from_u64` spike. |

```bash
cargo build --workspace
cargo install cargo-build-sbf --version 4.6.0 --locked
cargo build-sbf --manifest-path crates/program/Cargo.toml
SBF_OUT_DIR=target/deploy cargo test --workspace
```
