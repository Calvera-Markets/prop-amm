# Verification

Lean 4 project for the `core` Aeneas proofs.

The Phase 0 spike extracts `fp48_from_u64` through Charon and Aeneas,
pins the toolchains, and builds one trivial Lean proof. Extraction now
also covers `fp48`, `trunc_shr48`, `trunc_div`, signed `ceil_div`, the
signed 256-bit limb type, integer square root, the square-root
adjustment, curve `apply_mode`, oracle mode shaping, mode scales,
the curve band value with the threshold chain, the oracle band
value, the quote pipeline, finish search, and the acceptance checks. Production
proofs cover the later quote functions.

This directory is not a Cargo workspace member.

## Layout

| Path | Contents |
| --- | --- |
| `llbc/` | Charon LLBC for the toy crate |
| `Generated/` | Aeneas Lean output. Do not edit by hand |
| `Proofs/` | Hand-written Lean proofs |
| `PropammCore.lean` | Lake root that imports the generated model and the proofs |

## Pins

| Tool | Pin |
| --- | --- |
| Aeneas | `b434e6e83413c88a359dd15a2068885ccc4744c2` (`nightly-2026.11.30-b434e6e`) |
| Charon | `d8d7ce8db0d39b017f79d139ecf838134e22c14e` (the commit in that Aeneas tree's `charon-pin`) |
| Lean | `leanprover/lean4:v4.36.0` (`verification/lean-toolchain`) |
| Charon rustc | `nightly-2026-11-25` |

`scripts/install_aeneas.py` downloads the matching prebuilt Aeneas
release, checks the SHA-256 recorded in `pins.json`, and installs the
Charon rustc toolchain. `pins.json`, `lakefile.toml`, and
`lake-manifest.json` must stay in agreement.

## Rebuild the spike

```bash
python3 scripts/install_aeneas.py
export PATH="$PWD/verification/.aeneas:$PATH"
bash scripts/extract_aeneas_spike.sh
python3 scripts/check_aeneas_spike.py
cd verification && lake exe cache get && lake build
```

Run extraction and `lake build` locally. CI stays on the workspace
checks and does not install Charon or Aeneas.
