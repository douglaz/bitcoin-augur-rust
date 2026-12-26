import Augur.Simulation

/-! Steps from one level to the full quote. The results are restated plainly in `Theorems.lean`. -/

namespace Augur

/-- `r` holds at every position of two lists of the same length. -/
def Each (r : α → β → Prop) : List α → List β → Prop
  | [], [] => True
  | x :: xs, y :: ys => r x y ∧ Each r xs ys
  | _, _ => False

theorem Each.length {r : α → β → Prop} : ∀ {a : List α} {b : List β}, Each r a b → a.length = b.length
  | [], [], _ => rfl
  | _ :: _, _ :: _, h => by simp [Each.length h.2]

theorem Each.refl {r : α → α → Prop} (h : ∀ x, r x x) : ∀ l : List α, Each r l l
  | [] => trivial
  | x :: l => ⟨h x, Each.refl h l⟩

theorem Each.trans {r : α → α → Prop} (h : ∀ x y z, r x y → r y z → r x z) :
    ∀ {a b c : List α}, Each r a b → Each r b c → Each r a c
  | [], [], [], _, _ => trivial
  | _ :: _, _ :: _, _ :: _, h1, h2 => ⟨h _ _ _ h1.1 h2.1, Each.trans h h1.2 h2.2⟩

theorem Each.map {r : α → β → Prop} {q : γ → δ → Prop} {f : α → γ} {g : β → δ} (h : ∀ x y, r x y → q (f x) (g y)) :
    ∀ {a : List α} {b : List β}, Each r a b → Each q (a.map f) (b.map g)
  | [], [], _ => trivial
  | _ :: _, _ :: _, h' => ⟨h _ _ h'.1, Each.map h h'.2⟩

theorem Each.zipWith {r : α → β → Prop} {q : γ → δ → Prop} {p : ε → ζ → Prop} {f : α → γ → ε} {g : β → δ → ζ}
    (h : ∀ x y z w, r x y → q z w → p (f x z) (g y w)) :
    ∀ {a : List α} {b : List β} {c : List γ} {d : List δ},
      Each r a b → Each q c d → Each p (List.zipWith f a c) (List.zipWith g b d)
  | [], [], _, _, _, _ => by simp [Each]
  | _ :: _, _ :: _, [], [], _, _ => trivial
  | _ :: _, _ :: _, _ :: _, _ :: _, h1, h2 => ⟨h _ _ _ _ h1.1 h2.1, Each.zipWith h h1.2 h2.2⟩

theorem Each.above {a b : List Rat} (h : Each (· ≤ ·) a b) (j : Nat) : above a j ≤ above b j := by
  induction a generalizing b j with
  | nil => cases b <;> simp_all [Each]
  | cons x a ih =>
    cases b with
    | nil => exact h.elim
    | cons y b =>
      cases j with
      | zero => simp
      | succ j => have := ih h.2 j; have := h.1; simp only [above_cons]; grind

/-! ### One level -/

/-- What the simulation is given: one weight per level, none of them negative. -/
structure Sound (floor : Int) (l : List Rat) : Prop where
  length : l.length = size floor
  nonNegative : NonNegative l

theorem room_nonneg (n : Nat) : 0 ≤ (n : Rat) * blockRoom :=
  Rat.mul_nonneg (by exact_mod_cast Nat.zero_le n) (by decide +kernel)

theorem simulatedLevel_eq {floor : Int} (hf : floor ≤ topBucket) {waiting inflow : List Rat} (hw : Sound floor waiting)
    (hi : Sound floor inflow) (blocks : Nat) {expected : Nat} (he : 1 ≤ expected) :
    simulatedLevel floor waiting inflow blocks expected = comparedLevel floor waiting inflow blocks expected := by
  have hb : (0 : Rat) ≤ blocks := by exact_mod_cast Nat.zero_le blocks
  have he' : (0 : Rat) < expected := by exact_mod_cast he
  have hshare : NonNegative (inflow.map (· * ((blocks : Rat) / (expected : Rat)))) := by
    intro x hx
    obtain ⟨y, hy, rfl⟩ := List.mem_map.1 hx
    exact Rat.mul_nonneg (hi.nonNegative y hy) (div_nonneg hb he')
  have hlen : waiting.length = (inflow.map (· * ((blocks : Rat) / (expected : Rat)))).length := by
    simp [hw.length, hi.length]
  have hlen' := simulate_length hlen expected
  rw [simulatedLevel, ite_eq_right (by omega), comparedLevel]
  refine lowestCleared_eq hf (simulate_nonNegative hw.nonNegative _) (by simp [hlen', hi.length]) ?_ ?_
  · simpa [hlen', ← hi.length, hw.length] using fitting_le blocks waiting inflow (expected * blockRoom)
  · intro j hj
    rw [above_simulate hshare hw.nonNegative hlen, above_map_mul, le_fitting_iff hb hw.nonNegative hi.nonNegative
      (by rw [hw.length, hi.length]) (room_nonneg _) (by simpa [hlen', hi.length, hw.length] using hj)]
    have : (expected : Rat) * (above inflow j * (blocks / expected)) = blocks * above inflow j := by grind
    grind

/-- More waiting, more arriving or fewer expected blocks never lower a level. -/
theorem comparedLevel_mono {floor : Int} {waiting waiting' inflow inflow' : List Rat} (hw : Sound floor waiting)
    (hw' : Sound floor waiting') (hi : Sound floor inflow) (hi' : Sound floor inflow')
    (h1 : ∀ j, above waiting j ≤ above waiting' j) (h2 : ∀ j, above inflow j ≤ above inflow' j)
    (blocks : Nat) {expected expected' : Nat} (he : expected' ≤ expected) :
    comparedLevel floor waiting inflow blocks expected ≤ comparedLevel floor waiting' inflow' blocks expected' := by
  have hb : (0 : Rat) ≤ blocks := by exact_mod_cast Nat.zero_le blocks
  have hle := fitting_le blocks waiting' inflow' (expected' * blockRoom)
  have hr : (expected' : Rat) * blockRoom ≤ expected * blockRoom :=
    Rat.mul_le_mul_of_nonneg_right (by exact_mod_cast he) (by decide +kernel)
  have hfit := (le_fitting_iff hb hw'.nonNegative hi'.nonNegative (by rw [hw'.length, hi'.length]) (room_nonneg expected')
    hle).1 (Nat.le_refl _)
  have := Rat.mul_le_mul_of_nonneg_left (h2 (fitting blocks waiting' inflow' (expected' * blockRoom))) hb
  have := h1 (fitting blocks waiting' inflow' (expected' * blockRoom))
  have := (le_fitting_iff hb hw.nonNegative hi.nonNegative (by rw [hw.length, hi.length]) (room_nonneg expected)
    (by rw [hw.length, ← hw'.length]; exact hle)).2 (by grind)
  unfold comparedLevel
  omega

/-! ### Blend and final step -/

theorem blend_mono {a a' b b' w : Rat} (h0 : 0 ≤ w) (h1 : w ≤ 1) (ha : a ≤ a') (hb : b ≤ b') :
    a * (1 - w) + b * w ≤ a' * (1 - w) + b' * w := by
  have := Rat.mul_le_mul_of_nonneg_right ha (show 0 ≤ 1 - w by grind)
  have := Rat.mul_le_mul_of_nonneg_right hb h0
  grind

theorem neverAbove_mono {p p' : Rat} (hp : p ≤ p') : ∀ {a b : List Rat}, Each (· ≤ ·) a b →
    Each (· ≤ ·) (neverAbove p a) (neverAbove p' b)
  | [], [], _ => trivial
  | _ :: _, _ :: _, h => ⟨by have := h.1; grind, neverAbove_mono (by have := h.1; grind) h.2⟩

theorem neverRising_mono : ∀ {a b : List Rat}, Each (· ≤ ·) a b → Each (· ≤ ·) (neverRising a) (neverRising b)
  | [], [], _ => trivial
  | _ :: _, _ :: _, h => ⟨h.1, neverAbove_mono h.1 h.2⟩

theorem neverAbove_sorted (p : Rat) (l : List Rat) : (p :: neverAbove p l).Pairwise (· ≥ ·) := by
  induction l generalizing p with
  | nil => simp [neverAbove]
  | cons x l ih =>
    have h := ih (min x p)
    rw [neverAbove]
    refine List.pairwise_cons.2 ⟨fun y hy => ?_, h⟩
    rcases List.mem_cons.1 hy with rfl | hy
    · grind
    · have := (List.pairwise_cons.1 h).1 y hy; grind

/-- One quote costs at most as much as another. No quote counts as the most expensive answer. -/
def CostsAtMost : Option Rat → Option Rat → Prop
  | _, none => True
  | some a, some b => a ≤ b
  | none, some _ => False

theorem costsAtMost_refl : ∀ q, CostsAtMost q q
  | none => trivial
  | some _ => Rat.le_refl

theorem costsAtMost_limit (ceiling : Rat) {a b : Rat} (h : a ≤ b) :
    CostsAtMost (if a ≤ ceiling then some a else none) (if b ≤ ceiling then some b else none) := by
  split <;> split <;> simp_all [CostsAtMost]
  grind

/-- Every part of one state is at most the same part of another. -/
structure State.AtMost (s s' : State) : Prop where
  waiting : Each (· ≤ ·) s.waiting s'.waiting
  short : Each (· ≤ ·) s.short s'.short
  long : Each (· ≤ ·) s.long s'.long

structure State.Sound (floor : Int) (s : State) : Prop where
  waiting : Augur.Sound floor s.waiting
  short : Augur.Sound floor s.short
  long : Augur.Sound floor s.long

/-- The same wait with at most as many expected blocks, up to 288 blocks, where the blend is an average. -/
def Surer (surer target : Target) : Prop :=
  surer.blocks = target.blocks ∧ surer.expected ≤ target.expected ∧ 0 ≤ target.blocks ∧ target.blocks ≤ 288

theorem longShare_range (blocks : Rat) : (0 ≤ longShare blocks ∧ longShare blocks ≤ 1) ↔ 0 ≤ blocks ∧ blocks ≤ 288 := by
  have e : longShare blocks = blocks * (288 - blocks) / 20736 := by unfold longShare; grind
  have sq : longShare blocks = 1 - (1 - blocks / 144) * (1 - blocks / 144) := by unfold longShare; grind
  constructor
  · intro ⟨h, _⟩
    have h : 0 ≤ blocks * (288 - blocks) := by grind
    constructor
    · refine Rat.not_lt.1 fun hb => ?_
      have := Rat.mul_pos (show 0 < -blocks by grind) (show 0 < 288 - blocks by grind)
      grind
    · refine Rat.not_lt.1 fun hb => ?_
      have := Rat.mul_pos (show 0 < blocks by grind) (show 0 < blocks - 288 by grind)
      grind
  · intro ⟨h1, h2⟩
    have := Rat.mul_nonneg h1 (show 0 ≤ 288 - blocks by grind)
    refine ⟨by grind, ?_⟩
    rcases Rat.le_total (a := 0) (b := 1 - blocks / 144) with h | h
    · have := Rat.mul_nonneg h h; grind
    · have := Rat.mul_nonneg (show 0 ≤ -(1 - blocks / 144) by grind) (show 0 ≤ -(1 - blocks / 144) by grind); grind

theorem blended_mono {floor : Int} {s s' : State} (hs : s.Sound floor) (hs' : s'.Sound floor) (h : s.AtMost s')
    {target surer : Target} (ht : Surer surer target) :
    blended comparedLevel floor s target ≤ blended comparedLevel floor s' surer := by
  obtain ⟨hb, he, h0, h1⟩ := ht
  obtain ⟨w0, w1⟩ := (longShare_range target.blocks).2 ⟨h0, h1⟩
  simp only [blended, hb]
  refine blend_mono w0 w1 ?_ ?_
  · exact_mod_cast comparedLevel_mono hs.waiting hs'.waiting hs.short hs'.short h.waiting.above h.short.above _ he
  · exact_mod_cast comparedLevel_mono hs.waiting hs'.waiting hs.long hs'.long h.waiting.above h.long.above _ he

theorem answer_mono {config : Config} {s s' : State} (hs : s.Sound config.floor) (hs' : s'.Sound config.floor)
    (h : s.AtMost s') {targets surer : List Target} (ht : Each (fun t u => Surer u t) targets surer) :
    Each CostsAtMost (answer comparedLevel config (some s) targets) (answer comparedLevel config (some s') surer) := by
  have levels := neverRising_mono (Each.map (r := fun t u => Surer u t) (q := (· ≤ ·))
    (fun _ _ => blended_mono hs hs' h) ht)
  simp only [answer]
  exact Each.map (r := (· ≤ ·)) (fun _ _ => costsAtMost_limit config.ceiling) levels

end Augur
