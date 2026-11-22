#!/usr/bin/env bash
# Charon -> LLBC -> Aeneas -> Lean extraction for the quote math spike.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CORE_DIR="$ROOT/crates/core"
VERIF_DIR="$ROOT/verification"
LLBC_DIR="$VERIF_DIR/llbc"
LLBC_FILE="$LLBC_DIR/propamm_core.llbc"
GENERATED_DIR="$VERIF_DIR/Generated"

PREBUILT_DIR="$VERIF_DIR/.aeneas"
if [[ -d "$PREBUILT_DIR" ]]; then
  PATH="$PREBUILT_DIR:$PATH"
fi

CHARON_BIN="${CHARON_BIN:-charon}"
AENEAS_BIN="${AENEAS_BIN:-aeneas}"

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "extract_aeneas_spike: missing command '$1'" >&2
    exit 1
  fi
}

need_cmd "$CHARON_BIN"
need_cmd "$AENEAS_BIN"

mkdir -p "$LLBC_DIR" "$GENERATED_DIR"

echo "extract_aeneas_spike: Charon $($CHARON_BIN version 2>/dev/null || $CHARON_BIN --version || true)"
echo "extract_aeneas_spike: Aeneas $($AENEAS_BIN -version 2>/dev/null || true)"

# Extract the fp48 constructors, rounding primitives, the 256-bit type,
# integer square root, the square-root adjustment, mode shaping, the
# curve band value with the threshold chain, the oracle band value,
# the quote pipeline, finish search, and the acceptance checks. Charon still compiles
# the no_std crate.
(
  cd "$CORE_DIR"
  "$CHARON_BIN" cargo --preset=aeneas --dest-file="$LLBC_FILE" \
    --start-from=propamm_core::math::fp48::fp48_from_u64 \
    --start-from=propamm_core::math::fp48::fp48 \
    --start-from=propamm_core::math::fp48::trunc_shr48 \
    --start-from=propamm_core::math::fp48::trunc_shr48_wide \
    --start-from=propamm_core::math::fp48::trunc_div \
    --start-from=propamm_core::math::fp48::trunc_div_wide \
    --start-from=propamm_core::math::fp48::ceil_div \
    --start-from=propamm_core::math::fp48::ceil_div_wide \
    --start-from=propamm_core::math::fp48::FP48_ONE \
    --start-from=propamm_core::math::fp48::FP48_FRAC_BITS \
    --start-from=propamm_core::math::i256::I256 \
    --start-from=propamm_core::math::sqrt::isqrt \
    --start-from=propamm_core::math::sqrt::sqrt_adjust \
    --start-from=propamm_core::math::sqrt::SQRT_ROOT_SHIFT \
    --start-from=propamm_core::math::mode::apply_mode \
    --start-from=propamm_core::math::mode::oracle_mode \
    --start-from=propamm_core::math::mode::oracle_mode_with_drop \
    --start-from=propamm_core::math::mode::mode_scale \
    --start-from=propamm_core::math::curve::curve_band_value \
    --start-from=propamm_core::math::oracle::oracle_band_value \
    --start-from=propamm_core::pipeline::quote_pipeline \
    --start-from=propamm_core::finish::finish_search \
    --start-from=propamm_core::accept::accept_setup \
    --start-from=propamm_core::accept::accept_ladder \
    --start-from=propamm_core::accept::accept_schedule \
    --start-from=propamm_core::accept::accept_curve_bands \
    --start-from=propamm_core::accept::accept_oracle_bands \
    --start-from=propamm_core::accept::curve_check \
    --start-from=propamm_core::accept::curve_band_probe \
    --start-from=propamm_core::accept::bound_fit \
    -- --lib
)

if [[ ! -s "$LLBC_FILE" ]]; then
  echo "extract_aeneas_spike: Charon did not produce $LLBC_FILE" >&2
  exit 1
fi

# Generated Lean lives only under Generated/. Proofs stay in Proofs/.
find "$GENERATED_DIR" -type f -name '*.lean' -delete

"$AENEAS_BIN" -backend lean -abort-on-error -warnings-as-errors \
  -dest "$VERIF_DIR" -subdir Generated -namespace propamm_core \
  "$LLBC_FILE"

if ! find "$GENERATED_DIR" -type f -name '*.lean' | grep -q .; then
  echo "extract_aeneas_spike: Aeneas did not generate Lean sources" >&2
  find "$GENERATED_DIR" -name '*.lean' -print >&2
  exit 1
fi

echo "extract_aeneas_spike: ok"
echo "  LLBC: $LLBC_FILE"
find "$GENERATED_DIR" -name '*.lean' | sort
