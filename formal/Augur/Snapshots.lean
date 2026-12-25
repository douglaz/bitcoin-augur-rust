import Augur.Quote

/-! Steps from snapshots to weights and inflow. The results are restated plainly in `Theorems.lean`. -/

namespace Augur

/-! ### Weights -/

theorem foldl_weights_size (floor : Int) (buckets : List (Int × Nat)) (all : Array Nat) :
    (buckets.foldl (init := all) fun all (bucket, weight) =>
      if bucket < floor then all else all.modify (topBucket - min bucket topBucket).toNat (· + weight)).size = all.size := by
  induction buckets generalizing all with
  | nil => rfl
  | cons b l ih => simp only [List.foldl_cons]; rw [ih]; split <;> simp

@[simp] theorem weights_length (floor : Int) (s : Snapshot) : (weights floor s).length = size floor := by
  have := foldl_weights_size floor s.buckets (Array.replicate (size floor) 0)
  simpa [weights] using this

theorem Each.modify_add {a b : List Nat} (h : Each (· ≤ ·) a b) (i w : Nat) :
    Each (· ≤ ·) (a.modify i (· + w)) (b.modify i (· + w)) := by
  induction a generalizing b i with
  | nil => cases b <;> simp_all [Each]
  | cons x a ih =>
    cases b with
    | nil => exact h.elim
    | cons y b =>
      cases i with
      | zero => exact ⟨Nat.add_le_add_right h.1 w, h.2⟩
      | succ i => exact ⟨h.1, ih h.2 i⟩

theorem each_le_modify_add (a : List Nat) (i w : Nat) : Each (· ≤ ·) a (a.modify i (· + w)) := by
  induction a generalizing i with
  | nil => simp [Each]
  | cons x a ih =>
    cases i with
    | zero => exact ⟨Nat.le_add_right x w, Each.refl Nat.le_refl a⟩
    | succ i => exact ⟨Nat.le_refl x, ih i⟩

theorem foldl_weights_mono (floor : Int) (buckets : List (Int × Nat)) {a b : Array Nat}
    (h : Each (· ≤ ·) a.toList b.toList) :
    Each (· ≤ ·)
      (buckets.foldl (init := a) fun all (bucket, weight) =>
        if bucket < floor then all else all.modify (topBucket - min bucket topBucket).toNat (· + weight)).toList
      (buckets.foldl (init := b) fun all (bucket, weight) =>
        if bucket < floor then all else all.modify (topBucket - min bucket topBucket).toNat (· + weight)).toList := by
  induction buckets generalizing a b with
  | nil => exact h
  | cons x l ih =>
    simp only [List.foldl_cons]
    refine ih ?_
    split
    · exact h
    · simpa using h.modify_add _ _

theorem le_foldl_weights (floor : Int) (buckets : List (Int × Nat)) (a : Array Nat) :
    Each (· ≤ ·) a.toList
      (buckets.foldl (init := a) fun all (bucket, weight) =>
        if bucket < floor then all else all.modify (topBucket - min bucket topBucket).toNat (· + weight)).toList := by
  induction buckets generalizing a with
  | nil => exact Each.refl Nat.le_refl _
  | cons x l ih =>
    simp only [List.foldl_cons]
    refine Each.trans (r := (· ≤ ·)) (fun _ _ _ => Nat.le_trans) ?_ (ih _)
    split
    · exact Each.refl Nat.le_refl _
    · simpa using each_le_modify_add _ _ _

/-- The same snapshot with more transactions. -/
def Snapshot.plus (s : Snapshot) (extra : List (Int × Nat)) : Snapshot := { s with buckets := extra ++ s.buckets }

theorem weights_plus (floor : Int) (s : Snapshot) (extra : List (Int × Nat)) :
    Each (· ≤ ·) (weights floor s) (weights floor (s.plus extra)) := by
  simp only [weights, Snapshot.plus, List.foldl_append]
  exact foldl_weights_mono floor s.buckets (le_foldl_weights floor extra _)

/-! ### Inflow -/

@[simp] theorem added_length (floor : Int) (l : List (Snapshot × Snapshot)) : (added floor l).length = size floor := by
  induction l with
  | nil => simp [added]
  | cons p l ih => simp only [added, List.foldr_cons] at ih ⊢; simp [ih]

theorem factor_nonneg {n : Int} (h : 0 < n) : (0 : Rat) ≤ 600 / (n : Rat) :=
  div_nonneg (by decide +kernel) (by exact_mod_cast h)

theorem natCast_nonneg (n : Nat) : (0 : Rat) ≤ n := by exact_mod_cast Nat.zero_le n

theorem inflow_sound {floor window : Int} {ordered : List Snapshot} {l : List Rat}
    (h : inflow floor window ordered = some l) : Sound floor l := by
  simp only [inflow] at h
  split at h
  · simp at h
  · next hs =>
    simp only [Option.some.injEq] at h
    subst h
    refine ⟨by simp, fun x hx => ?_⟩
    obtain ⟨n, _, rfl⟩ := List.mem_map.1 hx
    exact Rat.mul_nonneg (natCast_nonneg n) (factor_nonneg (Int.not_le.1 hs))

theorem state_eq_some {floor : Int} {ordered : List Snapshot} {s : State} (h : state floor ordered = some s) :
    ∃ latest, ordered.getLast? = some latest ∧ inflow floor shortWindow ordered = some s.short ∧
      inflow floor longWindow ordered = some s.long ∧
      s.waiting = List.zipWith (fun (weight : Nat) arriving => (weight : Rat) + arriving / 2) (weights floor latest)
        s.short := by
  simp only [state, Option.bind_eq_some_iff, Option.map_eq_some_iff] at h
  obtain ⟨latest, h1, short, h2, long, h3, rfl⟩ := h
  exact ⟨latest, h1, h2, h3, rfl⟩

theorem waiting_nonNegative (w : List Nat) {a : List Rat} (h : NonNegative a) :
    NonNegative (List.zipWith (fun (weight : Nat) arriving => (weight : Rat) + arriving / 2) w a) := by
  induction w generalizing a with
  | nil => simp [NonNegative]
  | cons x w ih =>
    cases a with
    | nil => simp [NonNegative]
    | cons y a =>
      intro z hz
      simp only [List.zipWith_cons_cons, List.mem_cons] at hz
      rcases hz with rfl | hz
      · have := h.head; have := natCast_nonneg x; grind
      · exact ih h.tail z hz

theorem state_sound {floor : Int} {ordered : List Snapshot} {s : State} (h : state floor ordered = some s) :
    s.Sound floor := by
  obtain ⟨latest, _, h2, h3, h4⟩ := state_eq_some h
  have := inflow_sound h2
  exact ⟨⟨by simp [h4, this.length], h4 ▸ waiting_nonNegative _ this.nonNegative⟩, this, inflow_sound h3⟩

/-! ### Data that is needed -/

theorem exists_pos_of_sum_pos {l : List Int} (h : 0 < l.sum) : ∃ x ∈ l, 0 < x := by
  induction l with
  | nil => simp at h
  | cons x l ih =>
    simp only [List.sum_cons] at h
    by_cases hx : 0 < x
    · exact ⟨x, by simp, hx⟩
    · obtain ⟨y, hy, hy'⟩ := ih (by omega)
      exact ⟨y, by simp [hy], hy'⟩

theorem mem_pairs {window : Int} {ordered : List Snapshot} {a b : Snapshot} (h : (a, b) ∈ pairs window ordered) :
    a ∈ recent window ordered ∧ b ∈ recent window ordered ∧ a.height = b.height := by
  simp only [pairs, List.mem_filterMap, Option.bind_eq_some_iff, Option.map_eq_some_iff, Prod.mk.injEq] at h
  obtain ⟨height, _, first, h1, last, h2, rfl, rfl⟩ := h
  have h1 := List.mem_filter.1 (List.mem_of_head? h1)
  have h2 := List.mem_filter.1 (List.mem_of_getLast? h2)
  simp_all

theorem exists_pair_of_seconds {window : Int} {ordered : List Snapshot} (h : 0 < seconds (pairs window ordered)) :
    ∃ a ∈ recent window ordered, ∃ b ∈ recent window ordered, a.height = b.height ∧ a.time < b.time := by
  obtain ⟨x, hx, hpos⟩ := exists_pos_of_sum_pos (l := (pairs window ordered).map fun pair => pair.2.time - pair.1.time)
    (by unfold seconds at h; omega)
  obtain ⟨⟨a, b⟩, hp, rfl⟩ := List.mem_map.1 hx
  obtain ⟨ha, hb, hab⟩ := mem_pairs hp
  exact ⟨a, ha, b, hb, hab, by simp only at hpos; omega⟩

/-- Time between the first and the last snapshot of a list. -/
def gap (same : List Snapshot) : Int :=
  ((same.head?.bind fun first => same.getLast?.map fun last => (first, last)).map fun pair =>
    pair.2.time - pair.1.time).getD 0

theorem gap_mono {same more : List Snapshot} (hsub : ∀ x ∈ same, x ∈ more)
    (hs : more.Pairwise (·.time ≤ ·.time)) : gap same ≤ gap more := by
  have inside : ∀ x ∈ more, ∃ a b, more.head? = some a ∧ more.getLast? = some b ∧ a.time ≤ x.time ∧ x.time ≤ b.time := by
    intro x hx
    obtain ⟨a, l, rfl⟩ := List.exists_cons_of_ne_nil (List.ne_nil_of_mem hx)
    refine ⟨a, (a :: l).getLast (by simp), rfl, List.getLast?_eq_some_getLast _, ?_, ?_⟩
    · rcases List.mem_cons.1 hx with rfl | hx
      · exact Int.le_refl _
      · exact (List.pairwise_cons.1 hs).1 x hx
    · rw [← List.dropLast_concat_getLast (l := a :: l) (by simp)] at hx hs
      rcases List.mem_append.1 hx with hx | hx
      · exact (List.pairwise_append.1 hs).2.2 x hx _ (by simp)
      · simp at hx; subst hx; exact Int.le_refl _
  cases hf : same.head? with
  | none =>
    have : gap same = 0 := by simp [gap, hf]
    rw [this]
    cases more with
    | nil => simp [gap]
    | cons x l => obtain ⟨a, b, ha, hb, h1, h2⟩ := inside x (by simp); simp only [gap, ha, hb]; simp; omega
  | some x =>
    cases hl : same.getLast? with
    | none => simp_all
    | some y =>
      obtain ⟨a, b, ha, hb, h1, _⟩ := inside x (hsub x (List.mem_of_head? hf))
      obtain ⟨a', b', ha', hb', _, h2⟩ := inside y (hsub y (List.mem_of_getLast? hl))
      simp only [gap, hf, hl, ha, hb]
      simp_all
      omega

theorem sum_filterMap (f : α → Option β) (g : β → Int) (l : List α) :
    ((l.filterMap f).map g).sum = (l.map fun x => ((f x).map g).getD 0).sum := by
  induction l with
  | nil => rfl
  | cons x l ih => cases h : f x <;> simp [h, ih]

theorem sum_map_le {f g : α → Int} (h : ∀ x, f x ≤ g x) (l : List α) : (l.map f).sum ≤ (l.map g).sum := by
  induction l with
  | nil => simp
  | cons x l ih => have := h x; simp only [List.map_cons, List.sum_cons]; omega

/-- A longer window never sees less time, so data in the short window is data in the long one. -/
theorem seconds_mono {ordered : List Snapshot} (hs : ordered.Pairwise (·.time ≤ ·.time)) {short long : Int}
    (h : short ≤ long) : seconds (pairs short ordered) ≤ seconds (pairs long ordered) := by
  unfold seconds pairs
  rw [sum_filterMap, sum_filterMap]
  refine Int.ediv_le_ediv (by decide) (sum_map_le (fun height => ?_) _)
  refine gap_mono (same := (recent short ordered).filter (·.height = height))
    (more := (recent long ordered).filter (·.height = height)) (fun x hx => ?_) ?_
  · unfold recent at *
    split at * <;> simp_all
    omega
  · refine List.Pairwise.filter _ ?_
    unfold recent
    split
    · simp
    · exact hs.filter _

/-! ### More transactions in the latest snapshot -/

/-- The same times and heights, and at least as much added. -/
def AddsAtMost (floor : Int) (p q : Snapshot × Snapshot) : Prop :=
  p.2.time - p.1.time = q.2.time - q.1.time ∧
    Each (· ≤ ·) (List.zipWith (· - ·) (weights floor p.2) (weights floor p.1))
      (List.zipWith (· - ·) (weights floor q.2) (weights floor q.1))

theorem AddsAtMost.refl (floor : Int) (p : Snapshot × Snapshot) : AddsAtMost floor p p :=
  ⟨rfl, Each.refl Nat.le_refl _⟩

theorem each_filterMap {r : β → γ → Prop} {f : α → Option β} {g : α → Option γ}
    (h : ∀ x, (f x = none ∧ g x = none) ∨ ∃ y z, f x = some y ∧ g x = some z ∧ r y z) :
    ∀ l : List α, Each r (l.filterMap f) (l.filterMap g)
  | [] => trivial
  | x :: l => by
    rcases h x with ⟨h1, h2⟩ | ⟨y, z, h1, h2, h3⟩
    · simpa [List.filterMap_cons, h1, h2] using each_filterMap h l
    · simpa [List.filterMap_cons, h1, h2] using ⟨h3, each_filterMap h l⟩

theorem recent_append (window : Int) (hw : 0 ≤ window) (earlier : List Snapshot) (latest : Snapshot) :
    recent window (earlier ++ [latest]) =
      earlier.filter (fun s => latest.time - window ≤ s.time) ++ [latest] := by
  have : latest.time - window ≤ latest.time := by omega
  simp [recent, List.filter_append, this]

theorem sub_self_le (floor : Int) (a b : Snapshot) :
    Each (· ≤ ·) (List.zipWith (· - ·) (weights floor a) (weights floor a))
      (List.zipWith (· - ·) (weights floor b) (weights floor b)) := by
  have zero : ∀ l : List Nat, List.zipWith (· - ·) l l = List.replicate l.length 0 := by
    intro l; induction l <;> simp_all [List.replicate_succ]
  rw [zero, zero, weights_length, weights_length]
  exact Each.refl Nat.le_refl _

theorem pairs_plus (floor window : Int) (hw : 0 ≤ window) (earlier : List Snapshot) (latest : Snapshot)
    (extra : List (Int × Nat)) :
    Each (AddsAtMost floor) (pairs window (earlier ++ [latest])) (pairs window (earlier ++ [latest.plus extra])) := by
  have heights : (earlier ++ [latest.plus extra]).map (·.height) = (earlier ++ [latest]).map (·.height) := by
    simp [Snapshot.plus]
  unfold pairs
  rw [heights, recent_append window hw, recent_append window hw]
  refine each_filterMap (fun height => ?_) _
  have ht : (latest.plus extra).time = latest.time := rfl
  have hh : (latest.plus extra).height = latest.height := rfl
  simp only [ht, List.filter_append, List.filter_cons, hh, List.filter_nil]
  generalize (earlier.filter fun s => latest.time - window ≤ s.time).filter (·.height = height) = same
  by_cases h : latest.height = height
  · right
    simp only [h, decide_true, ite_true]
    cases same with
    | nil => exact ⟨_, _, rfl, rfl, by simp [ht], sub_self_le floor _ _⟩
    | cons first rest =>
      have last : ∀ s : Snapshot, (first :: (rest ++ [s])).getLast? = some s := fun s => by
        rw [← List.cons_append, List.getLast?_append]; rfl
      refine ⟨(first, latest), (first, latest.plus extra), by simp [last], by simp [last], by simp [ht], ?_⟩
      exact Each.zipWith (r := (· ≤ ·)) (q := (· = ·)) (fun _ _ _ _ h1 h2 => by subst h2; omega)
        (weights_plus floor latest extra) (Each.refl (fun _ => rfl) _)
  · simp only [h, decide_false]
    cases hs : same.head?.bind fun first => same.getLast?.map fun last => (first, last) with
    | none => left; simpa using hs
    | some p => right; exact ⟨p, p, by simpa using hs, by simpa using hs, AddsAtMost.refl floor p⟩

theorem seconds_eq {floor : Int} : ∀ {l l' : List (Snapshot × Snapshot)}, Each (AddsAtMost floor) l l' →
    (l.map fun pair => pair.2.time - pair.1.time) = l'.map fun pair => pair.2.time - pair.1.time
  | [], [], _ => rfl
  | _ :: _, _ :: _, h => by simp only [List.map_cons, seconds_eq h.2]; exact congrArg (· :: _) h.1.1

theorem added_mono {floor : Int} : ∀ {l l' : List (Snapshot × Snapshot)}, Each (AddsAtMost floor) l l' →
    Each (· ≤ ·) (added floor l) (added floor l')
  | [], [], _ => Each.refl Nat.le_refl _
  | _ :: _, _ :: _, h =>
    Each.zipWith (r := (· ≤ ·)) (q := (· ≤ ·)) (fun _ _ _ _ => Nat.add_le_add) h.1.2 (added_mono h.2)

theorem inflow_eq_none {floor window : Int} {ordered : List Snapshot} :
    inflow floor window ordered = none ↔ seconds (pairs window ordered) ≤ 0 := by simp [inflow]

theorem seconds_plus (window : Int) (hw : 0 ≤ window) (earlier : List Snapshot) (latest : Snapshot)
    (extra : List (Int × Nat)) :
    seconds (pairs window (earlier ++ [latest.plus extra])) = seconds (pairs window (earlier ++ [latest])) := by
  unfold seconds; rw [seconds_eq (pairs_plus 0 window hw earlier latest extra)]

theorem inflow_plus {floor window : Int} (hw : 0 ≤ window) {earlier : List Snapshot} {latest : Snapshot}
    (extra : List (Int × Nat)) {l : List Rat} (h : inflow floor window (earlier ++ [latest]) = some l) :
    ∃ l', inflow floor window (earlier ++ [latest.plus extra]) = some l' ∧ Each (· ≤ ·) l l' := by
  have hp := pairs_plus floor window hw earlier latest extra
  have hs := seconds_plus window hw earlier latest extra
  simp only [inflow, hs] at h ⊢
  split at h
  · simp at h
  · next hpos =>
    simp only [Option.some.injEq] at h
    subst h
    rw [ite_eq_right hpos]
    exact ⟨_, rfl, Each.map (r := (· ≤ ·)) (fun _ _ hle =>
      Rat.mul_le_mul_of_nonneg_right (by exact_mod_cast hle) (factor_nonneg (Int.not_le.1 hpos))) (added_mono hp)⟩

theorem state_plus_none {floor : Int} {earlier : List Snapshot} {latest : Snapshot} (extra : List (Int × Nat))
    (h : state floor (earlier ++ [latest]) = none) : state floor (earlier ++ [latest.plus extra]) = none := by
  have short := seconds_plus shortWindow (by decide) earlier latest extra
  have long := seconds_plus longWindow (by decide) earlier latest extra
  by_cases h1 : seconds (pairs shortWindow (earlier ++ [latest])) ≤ 0
  · simp [state, inflow_eq_none.2 (short ▸ h1)]
  · by_cases h2 : seconds (pairs longWindow (earlier ++ [latest])) ≤ 0
    · simp [state, inflow_eq_none.2 (long ▸ h2)]
    · simp [state, inflow, h1, h2] at h

theorem state_plus {floor : Int} {earlier : List Snapshot} {latest : Snapshot} (extra : List (Int × Nat)) {s : State}
    (h : state floor (earlier ++ [latest]) = some s) :
    ∃ s', state floor (earlier ++ [latest.plus extra]) = some s' ∧ s.AtMost s' := by
  obtain ⟨latest', h1, h2, h3, h4⟩ := state_eq_some h
  simp only [List.getLast?_append, List.getLast?_singleton, Option.some_or, Option.some.injEq] at h1
  subst h1
  obtain ⟨short, hs, hs'⟩ := inflow_plus (by decide) extra h2
  obtain ⟨long, hl, hl'⟩ := inflow_plus (by decide) extra h3
  refine ⟨⟨_, short, long⟩, by simp only [state, List.getLast?_append, List.getLast?_singleton, Option.some_or,
    Option.bind_some, hs, hl, Option.map_some]; rfl, ?_, hs', hl'⟩
  rw [h4]
  refine Each.zipWith (r := (· ≤ ·)) (q := (· ≤ ·)) (fun x y a b hxy hab => ?_) (weights_plus floor latest extra) hs'
  have : (x : Rat) ≤ y := by exact_mod_cast hxy
  grind

end Augur
