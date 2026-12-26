import Augur.Model

/-! Why mining block by block equals one comparison. The results are restated plainly in `Theorems.lean`. -/

namespace Augur

/-- No entry is negative. -/
def NonNegative (l : List Rat) : Prop := ∀ x ∈ l, 0 ≤ x

/-- Total of the first `j` positions: everything paying at least the level `topBucket + 1 - j`. -/
def above (l : List Rat) (j : Nat) : Rat := (l.take j).sum

@[simp] theorem above_zero (l : List Rat) : above l 0 = 0 := by simp [above]
@[simp] theorem above_nil (j : Nat) : above [] j = 0 := by simp [above]
@[simp] theorem above_cons (x : Rat) (l : List Rat) (j : Nat) : above (x :: l) (j + 1) = x + above l j := by
  simp [above]

theorem NonNegative.tail {x : Rat} {l : List Rat} (h : NonNegative (x :: l)) : NonNegative l :=
  fun y hy => h y (List.mem_cons_of_mem _ hy)

theorem NonNegative.head {x : Rat} {l : List Rat} (h : NonNegative (x :: l)) : 0 ≤ x := h x List.mem_cons_self

theorem above_nonneg {l : List Rat} (h : NonNegative l) (j : Nat) : 0 ≤ above l j := by
  induction l generalizing j with
  | nil => simp
  | cons x l ih =>
    cases j with
    | zero => simp
    | succ j => have := ih h.tail j; have := h.head; grind [above_cons]

theorem div_nonneg {a b : Rat} (ha : 0 ≤ a) (hb : 0 < b) : 0 ≤ a / b := by
  rw [Rat.div_def]; exact Rat.mul_nonneg ha (Rat.le_of_lt (Rat.inv_pos.2 hb))

/-! ### Mining -/

@[simp] theorem mine_length (l : List Rat) (room : Rat) : (mine l room).length = l.length := by
  induction l generalizing room with
  | nil => rfl
  | cons x l ih => simp [mine, ih]

theorem mine_nonNegative (l : List Rat) (room : Rat) : NonNegative (mine l room) := by
  induction l generalizing room with
  | nil => simp [mine, NonNegative]
  | cons x l ih =>
    intro y hy
    simp only [mine, List.mem_cons] at hy
    rcases hy with rfl | hy
    · grind
    · exact ih _ y hy

/-- Seen from the top, a block removes exactly its room, or everything. -/
theorem above_mine {l : List Rat} (h : NonNegative l) {room : Rat} (hr : 0 ≤ room) (j : Nat) :
    above (mine l room) j = max 0 (above l j - room) := by
  induction l generalizing room j with
  | nil => simp [mine]; grind
  | cons x l ih =>
    cases j with
    | zero => simp; grind
    | succ j =>
      have := ih h.tail (room := room - min x room) (by grind) j
      have := above_nonneg h.tail j
      have := h.head
      simp only [mine, above_cons]
      grind

theorem zipWith_add_nonNegative {a b : List Rat} (ha : NonNegative a) (hb : NonNegative b) :
    NonNegative (List.zipWith (· + ·) a b) := by
  induction a generalizing b with
  | nil => simp [NonNegative]
  | cons x a ih =>
    cases b with
    | nil => simp [NonNegative]
    | cons y b =>
      intro z hz
      simp only [List.zipWith_cons_cons, List.mem_cons] at hz
      rcases hz with rfl | hz
      · have := ha.head; have := hb.head; grind
      · exact ih ha.tail hb.tail z hz

theorem above_zipWith_add {a b : List Rat} (h : a.length = b.length) (j : Nat) :
    above (List.zipWith (· + ·) a b) j = above a j + above b j := by
  induction a generalizing b j with
  | nil => cases b <;> simp_all; grind
  | cons x a ih =>
    cases b with
    | nil => simp at h
    | cons y b =>
      cases j with
      | zero => simp; grind
      | succ j => have := ih (by simpa using h) j; simp only [List.zipWith_cons_cons, above_cons]; grind

/-! ### The whole loop -/

@[simp] theorem simulate_length {share waiting : List Rat} (h : waiting.length = share.length) (n : Nat) :
    (simulate share n waiting).length = share.length := by
  induction n with
  | zero => simpa [simulate] using h
  | succ n ih => simp [simulate, ih]

theorem simulate_nonNegative {share waiting : List Rat} (hw : NonNegative waiting) (n : Nat) :
    NonNegative (simulate share n waiting) := by
  cases n with
  | zero => simpa [simulate] using hw
  | succ n => exact mine_nonNegative _ _

theorem above_simulate {share waiting : List Rat} (hs : NonNegative share) (hw : NonNegative waiting)
    (h : waiting.length = share.length) (n j : Nat) :
    above (simulate share n waiting) j = max 0 (above waiting j + n * above share j - n * blockRoom) := by
  induction n with
  | zero => have := above_nonneg hw j; simp [simulate]; grind
  | succ n ih =>
    rw [simulate, above_mine (zipWith_add_nonNegative (simulate_nonNegative hw n) hs) (by decide +kernel),
      above_zipWith_add (simulate_length h n), ih]
    have := above_nonneg hw j
    have hn : (0 : Rat) ≤ n := by exact_mod_cast Nat.zero_le n
    have e : ((n + 1 : Nat) : Rat) = n + 1 := by grind
    rw [e]
    rcases Rat.le_total (a := blockRoom) (b := above share j) with hc | hc
    · have := Rat.mul_le_mul_of_nonneg_left hc hn; grind
    · have := Rat.mul_le_mul_of_nonneg_left hc hn; grind

/-! ### Counting the levels that clear -/

theorem fitting_le (blocks : Rat) (waiting inflow : List Rat) (room : Rat) :
    fitting blocks waiting inflow room ≤ waiting.length := by
  induction waiting generalizing inflow room with
  | nil => simp [fitting]
  | cons x l ih =>
    cases inflow with
    | nil => simp [fitting]
    | cons a as => simp only [fitting, List.length_cons]; split <;> grind

theorem le_fitting_iff {blocks : Rat} (hb : 0 ≤ blocks) {waiting inflow : List Rat} (hw : NonNegative waiting)
    (hi : NonNegative inflow) (h : waiting.length = inflow.length) {room : Rat} (hr : 0 ≤ room) {j : Nat}
    (hj : j ≤ waiting.length) :
    j ≤ fitting blocks waiting inflow room ↔ above waiting j + blocks * above inflow j ≤ room := by
  induction waiting generalizing inflow room j with
  | nil => simp at hj; subst hj; simp; grind
  | cons x l ih =>
    cases inflow with
    | nil => simp at h
    | cons a as =>
      cases j with
      | zero => simp; grind
      | succ j =>
        have h1 := above_nonneg hw.tail j
        have h2 := Rat.mul_nonneg hb (above_nonneg hi.tail j)
        simp only [fitting, above_cons]
        split
        · have := ih hw.tail hi.tail (by simpa using h) (room := room - (x + blocks * a)) (by grind) (j := j)
            (by simpa using hj)
          grind
        · grind

theorem above_eq_zero_of_all_zero {l : List Rat} (h : ∀ x ∈ l, x = 0) (j : Nat) : above l j = 0 := by
  induction l generalizing j with
  | nil => simp
  | cons x l ih =>
    cases j with
    | zero => simp
    | succ j =>
      have := ih (fun y hy => h y (List.mem_cons_of_mem _ hy)) j
      have := h x List.mem_cons_self
      grind [above_cons]

/-- The first position with something left is where the totals stop being zero. -/
theorem above_eq_zero_iff {l : List Rat} (h : NonNegative l) {i : Nat} (hi : l.findIdx? (· ≠ 0) = some i) (j : Nat) :
    above l j = 0 ↔ j ≤ i := by
  induction l generalizing i j with
  | nil => simp at hi
  | cons x l ih =>
    have hx := h.head
    cases j with
    | zero => simp
    | succ j =>
      have := above_nonneg h.tail j
      by_cases h0 : x = 0
      · simp [List.findIdx?_cons, h0] at hi
        obtain ⟨k, hk, rfl⟩ := hi
        have := ih h.tail (by simpa using hk) j
        grind [above_cons]
      · simp [List.findIdx?_cons, h0] at hi
        grind [above_cons]

/-- `lowestCleared` is the lowest level at or above which nothing is left. -/
theorem lowestCleared_eq {floor : Int} (hf : floor ≤ topBucket) {left : List Rat} (h : NonNegative left)
    (hl : left.length = size floor) {n : Nat} (hn : n ≤ left.length)
    (hc : ∀ j ≤ left.length, above left j = 0 ↔ j ≤ n) : lowestCleared floor left = topBucket + 1 - n := by
  unfold lowestCleared size at *
  split
  · next hi =>
    have := (hc left.length (Nat.le_refl _)).1
      (above_eq_zero_of_all_zero (by simpa [List.findIdx?_eq_none_iff] using hi) _)
    omega
  · next hi =>
    have := above_eq_zero_iff h hi n
    have := (hc n hn).2 (Nat.le_refl _)
    grind
  · next i hi =>
    have hlt : i + 1 < left.length := (List.findIdx?_eq_some_iff_findIdx_eq.1 hi).1
    have h1 := (above_eq_zero_iff h hi n).1 ((hc n hn).2 (Nat.le_refl _))
    have h2 := (hc (i + 1) (by omega)).1 ((above_eq_zero_iff h hi (i + 1)).2 (Nat.le_refl _))
    omega

theorem above_map_mul (l : List Rat) (c : Rat) (j : Nat) : above (l.map (· * c)) j = above l j * c := by
  induction l generalizing j with
  | nil => simp
  | cons x l ih =>
    cases j with
    | zero => simp
    | succ j => have := ih j; simp only [List.map_cons, above_cons]; grind

end Augur
