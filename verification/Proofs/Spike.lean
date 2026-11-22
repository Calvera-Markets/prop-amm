import Aeneas
import Generated.PropammCore

open Aeneas Aeneas.Std Result

/-!
Spike proof: the extracted toy `fp48_from_u64` succeeds for every
`u64` input and returns `n * 2^48`. Production quote proofs come later.
-/

namespace propamm_core

/-- The toy constructor never fails and equals the spec `fp48(n)` shift. -/
theorem fp48_from_u64_spec (n : U64) :
    math.fp48.fp48_from_u64 n ⦃ r =>
      ∃ y, r = core.result.Result.Ok y ∧ y.val = n.val * 281474976710656 ⦄ := by
  unfold math.fp48.fp48_from_u64 math.fp48.FP48_ONE
  simp [lift]
  step as ⟨i, hi, hibv⟩
  have hi_val : i.val = 281474976710656 := by
    simp [hi]
    native_decide
  have hn_val : (UScalar.hcast IScalarTy.I128 n).val = n.val := by
    have hbound : n.val ≤ IScalar.max IScalarTy.I128 := by
      scalar_tac
    have hspec := UScalar.hcast_inBounds_spec IScalarTy.I128 n hbound
    simpa [lift, WP.spec_ok] using hspec
  have hfit :
      I128.min ≤ (UScalar.hcast IScalarTy.I128 n).val * i.val ∧
        (UScalar.hcast IScalarTy.I128 n).val * i.val ≤ I128.max := by
    constructor
    · simp [hn_val, hi_val]
      scalar_tac
    · simp [hn_val, hi_val]
      scalar_tac
  have hmul := I128.checked_mul_bv_spec (UScalar.hcast IScalarTy.I128 n) i
  cases hchk : I128.checked_mul (UScalar.hcast IScalarTy.I128 n) i with
  | none =>
    have hchk' :
        core.num.checked_mul_IScalar (UScalar.hcast IScalarTy.I128 n) i = none :=
      hchk
    rw [hchk'] at hmul
    exact (hmul hfit).elim
  | some shifted =>
    have hchk' :
        core.num.checked_mul_IScalar (UScalar.hcast IScalarTy.I128 n) i =
          some shifted :=
      hchk
    rw [hchk'] at hmul
    simp at hmul
    simp
    rw [hmul.2.2.1, hi_val]
    scalar_tac

end propamm_core
