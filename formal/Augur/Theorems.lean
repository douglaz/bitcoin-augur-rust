import Augur.Snapshots

/-! What is proved about the quotes that the program prints. Each statement has its meaning in one line above it.

A level fits when all the weight waiting at that level or higher, plus what arrives there during the wait, is no more
than the expected blocks can hold. `none` is no quote, and counts as dearer than any quote. -/

namespace Augur

/-- Total weight at bucket `b` or higher. -/
def atOrAbove (l : List Rat) (b : Int) : Rat := above l (topBucket + 1 - b).toNat

/-- The level `b` fits in the expected blocks. -/
def Fits (waiting inflow : List Rat) (blocks expected : Nat) (b : Int) : Prop :=
  atOrAbove waiting b + blocks * atOrAbove inflow b ≤ expected * blockRoom

/-! ## One level -/

/-- After mining block by block, nothing is left at a level or above it exactly when that level fits. -/
theorem confirms_iff {floor : Int} {waiting inflow : List Rat} (hw : Sound floor waiting) (hi : Sound floor inflow)
    (blocks : Nat) {expected : Nat} (he : 1 ≤ expected) (b : Int) :
    atOrAbove (simulate (inflow.map (· * ((blocks : Rat) / (expected : Rat)))) expected waiting) b = 0 ↔
      Fits waiting inflow blocks expected b := by
  have he' : (0 : Rat) < expected := by exact_mod_cast he
  have hshare : NonNegative (inflow.map (· * ((blocks : Rat) / (expected : Rat)))) := by
    intro x hx
    obtain ⟨y, hy, rfl⟩ := List.mem_map.1 hx
    exact Rat.mul_nonneg (hi.nonNegative y hy) (div_nonneg (natCast_nonneg blocks) he')
  rw [atOrAbove, above_simulate hshare hw.nonNegative (by simp [hw.length, hi.length]), above_map_mul]
  unfold Fits atOrAbove
  have : (expected : Rat) * (above inflow (topBucket + 1 - b).toNat * (blocks / expected)) =
    blocks * above inflow (topBucket + 1 - b).toNat := by grind
  grind

/-- The simulation and the comparison choose the same level. -/
theorem simulation_is_comparison {floor : Int} (hf : floor ≤ topBucket) {waiting inflow : List Rat}
    (hw : Sound floor waiting) (hi : Sound floor inflow) (blocks : Nat) {expected : Nat} (he : 1 ≤ expected) :
    simulatedLevel floor waiting inflow blocks expected = comparedLevel floor waiting inflow blocks expected :=
  simulatedLevel_eq hf hw hi blocks he

/-- A chosen level lies between the floor and one above the top bucket. -/
theorem level_range {floor : Int} (hf : floor ≤ topBucket) {waiting inflow : List Rat} (hw : Sound floor waiting)
    (blocks expected : Nat) : floor ≤ comparedLevel floor waiting inflow blocks expected ∧
      comparedLevel floor waiting inflow blocks expected ≤ topBucket + 1 := by
  have := fitting_le blocks waiting inflow (expected * blockRoom)
  have := hw.length
  unfold comparedLevel size at *
  omega

/-- The chosen level is the cheapest that fits: a level fits exactly when it is at or above the chosen one. -/
theorem level_is_cheapest {floor : Int} {waiting inflow : List Rat} (hw : Sound floor waiting) (hi : Sound floor inflow)
    (blocks expected : Nat) {b : Int} (h1 : floor ≤ b) (h2 : b ≤ topBucket) :
    comparedLevel floor waiting inflow blocks expected ≤ b ↔ Fits waiting inflow blocks expected b := by
  have := hw.length
  have := le_fitting_iff (natCast_nonneg blocks) hw.nonNegative hi.nonNegative (by rw [hw.length, hi.length])
    (room_nonneg expected) (j := (topBucket + 1 - b).toNat) (by unfold size at *; omega)
  unfold Fits atOrAbove comparedLevel
  rw [← this]
  omega

/-- The level above the top bucket, which stands for "none", is chosen exactly when no level fits. -/
theorem no_level_iff {floor : Int} (hf : floor ≤ topBucket) {waiting inflow : List Rat} (hw : Sound floor waiting)
    (hi : Sound floor inflow) (blocks expected : Nat) :
    comparedLevel floor waiting inflow blocks expected = topBucket + 1 ↔
      ∀ b, floor ≤ b → b ≤ topBucket → ¬ Fits waiting inflow blocks expected b := by
  have range := level_range hf hw (inflow := inflow) blocks expected
  constructor
  · intro h b h1 h2 hfit
    have := (level_is_cheapest hw hi blocks expected h1 h2).2 hfit
    omega
  · intro h
    refine Int.le_antisymm range.2 (Int.not_lt.1 fun hlt => ?_)
    have hle : comparedLevel floor waiting inflow blocks expected ≤ topBucket := by omega
    exact h _ range.1 hle ((level_is_cheapest hw hi blocks expected range.1 hle).1 (Int.le_refl _))

/-- More waiting or arriving weight never lowers a level. -/
theorem more_weight_never_lowers_a_level {floor : Int} {waiting waiting' inflow inflow' : List Rat}
    (hw : Sound floor waiting) (hw' : Sound floor waiting') (hi : Sound floor inflow) (hi' : Sound floor inflow')
    (h1 : Each (· ≤ ·) waiting waiting') (h2 : Each (· ≤ ·) inflow inflow') (blocks expected : Nat) :
    comparedLevel floor waiting inflow blocks expected ≤ comparedLevel floor waiting' inflow' blocks expected :=
  comparedLevel_mono hw hw' hi hi' h1.above h2.above blocks (Nat.le_refl _)

/-! ## The full quote -/

/-- The weights behind every quote meet the conditions of the theorems about one level. -/
theorem quote_weights_are_sound {floor : Int} {snapshots : List Snapshot} {s : State}
    (h : state floor (byTime snapshots) = some s) :
    Sound floor s.waiting ∧ Sound floor s.short ∧ Sound floor s.long :=
  have := state_sound h
  ⟨this.waiting, this.short, this.long⟩

/-- The program's quotes are the quotes of Block's simulation, wherever at least one block is expected. -/
theorem quotes_are_the_simulation (config : Config) (hf : config.floor ≤ topBucket) (snapshots : List Snapshot)
    (targets : List Target) (he : ∀ t ∈ targets, 1 ≤ t.expected) :
    quotes simulatedLevel config snapshots targets = quotes comparedLevel config snapshots targets := by
  unfold quotes
  cases h : state config.floor (byTime snapshots) with
  | none => rfl
  | some s =>
    have hs := state_sound h
    have : targets.map (blended simulatedLevel config.floor s) = targets.map (blended comparedLevel config.floor s) := by
      refine List.map_congr_left fun t ht => ?_
      unfold blended
      simp only [simulatedLevel_eq hf hs.waiting hs.short _ (he t ht), simulatedLevel_eq hf hs.waiting hs.long _ (he t ht)]
    simp only [answer, this]

/-- In particular for the default waits, at every confidence. -/
theorem default_quotes_are_the_simulation (config : Config) (hf : config.floor ≤ topBucket) (snapshots : List Snapshot)
    (i : Nat) (hi : i < confidences.length) :
    quotes simulatedLevel config snapshots (defaultTargets i) = quotes comparedLevel config snapshots (defaultTargets i) := by
  refine quotes_are_the_simulation config hf snapshots _ ?_
  have : ∀ i < 5, ∀ t ∈ defaultTargets i, 1 ≤ t.expected := by decide +kernel
  exact this i hi

/-- The program prints exactly these quotes. -/
theorem program_prints_quotes (config : Config) (snapshots : List Snapshot) (columns : List (List Target)) :
    quoteTable config snapshots columns = columns.map (quotes comparedLevel config snapshots) := rfl

/-- The weight given to the 24-hour inflow is between 0 and 1 exactly for waits from 0 to 288 blocks. -/
theorem blend_is_an_average_iff (blocks : Rat) :
    (0 ≤ longShare blocks ∧ longShare blocks ≤ 1) ↔ 0 ≤ blocks ∧ blocks ≤ 288 := longShare_range blocks

/-- Up to 288 blocks, the blend lies between the short and the long level. -/
theorem blend_is_between (rule : Rule) (floor : Int) (s : State) (t : Target) (h0 : 0 ≤ t.blocks) (h1 : t.blocks ≤ 288)
    {low high : Rat} (hs : low ≤ rule floor s.waiting s.short t.blocks.floor.toNat t.expected ∧
      rule floor s.waiting s.short t.blocks.floor.toNat t.expected ≤ high)
    (hl : low ≤ rule floor s.waiting s.long t.blocks.floor.toNat t.expected ∧
      rule floor s.waiting s.long t.blocks.floor.toNat t.expected ≤ high) :
    low ≤ blended rule floor s t ∧ blended rule floor s t ≤ high := by
  obtain ⟨w0, w1⟩ := (longShare_range t.blocks).2 ⟨h0, h1⟩
  have := blend_mono w0 w1 hs.1 hl.1
  have := blend_mono w0 w1 hs.2 hl.2
  unfold blended
  grind

/-- When no level fits for either inflow, a single wait gets no quote. -/
theorem no_quote_when_nothing_fits (config : Config) (hc : config.ceiling < topBucket + 1) (s : State) (t : Target)
    (hs : comparedLevel config.floor s.waiting s.short t.blocks.floor.toNat t.expected = topBucket + 1)
    (hl : comparedLevel config.floor s.waiting s.long t.blocks.floor.toNat t.expected = topBucket + 1) :
    answer comparedLevel config (some s) [t] = [none] := by
  have : ¬ blended comparedLevel config.floor s t ≤ config.ceiling := by
    simp only [blended, hs, hl]; grind
  simp [answer, neverRising, neverAbove, this]

/-- No quote is above the ceiling. -/
theorem quote_within_ceiling (rule : Rule) (config : Config) (snapshots : List Snapshot) (targets : List Target)
    {level : Rat} (h : some level ∈ quotes rule config snapshots targets) : level ≤ config.ceiling := by
  unfold quotes answer at h
  split at h
  · simp at h
  · obtain ⟨x, _, hx⟩ := List.mem_map.1 h
    split at hx <;> simp_all

/-- More confidence never gives a lower quote, for waits up to 288 blocks. -/
theorem more_confidence_never_cheaper (config : Config) (snapshots : List Snapshot) {targets surer : List Target}
    (h : Each (fun t u => Surer u t) targets surer) :
    Each CostsAtMost (quotes comparedLevel config snapshots targets) (quotes comparedLevel config snapshots surer) := by
  unfold quotes
  cases hs : state config.floor (byTime snapshots) with
  | none => exact Each.map (fun _ _ _ => trivial) h
  | some s =>
    have := state_sound hs
    exact answer_mono this this ⟨Each.refl (fun _ => Rat.le_refl) _, Each.refl (fun _ => Rat.le_refl) _,
      Each.refl (fun _ => Rat.le_refl) _⟩ h

/-- In particular, the default quotes, for 3 to 144 blocks, never fall from one confidence to the next. -/
theorem default_confidence (config : Config) (snapshots : List Snapshot) (i : Nat) (hi : i + 1 < confidences.length) :
    Each CostsAtMost (quotes comparedLevel config snapshots (defaultTargets i))
      (quotes comparedLevel config snapshots (defaultTargets (i + 1))) := by
  refine more_confidence_never_cheaper config snapshots ?_
  have hi : i < 4 := Nat.lt_of_succ_lt_succ hi
  match i, hi with
  | 0, _ | 1, _ | 2, _ | 3, _ => simp [defaultTargets, expectedBlocks, Each, Surer]; decide +kernel

/-- After the final step, a longer wait never costs more than a shorter one. -/
theorem longer_wait_never_dearer (rule : Rule) (config : Config) (snapshots : List Snapshot) (targets : List Target) :
    (quotes rule config snapshots targets).Pairwise fun sooner later => CostsAtMost later sooner := by
  unfold quotes answer
  split
  · exact List.pairwise_map.2 (List.pairwise_of_forall fun _ _ => trivial)
  · refine List.pairwise_map.2 (List.Pairwise.imp (fun h => costsAtMost_limit config.ceiling h) ?_)
    cases targets with
    | nil => simp [neverRising]
    | cons t rest => exact neverAbove_sorted _ _

/-- No quote at all without a whole second between snapshots of the same height in the last 30 minutes. -/
theorem no_quote_without_data (rule : Rule) (config : Config) (snapshots : List Snapshot) (targets : List Target)
    (h : seconds (pairs shortWindow (byTime snapshots)) ≤ 0) :
    quotes rule config snapshots targets = targets.map fun _ => none := by
  have : state config.floor (byTime snapshots) = none := by
    unfold state inflow
    cases (byTime snapshots).getLast? <;> simp [h]
  simp [quotes, answer, this]

/-- So any quote comes from two snapshots of the last 30 minutes with the same height and different times. -/
theorem quote_needs_two_snapshots (rule : Rule) (config : Config) (snapshots : List Snapshot) (targets : List Target)
    {level : Rat} (h : some level ∈ quotes rule config snapshots targets) :
    ∃ a ∈ recent shortWindow (byTime snapshots), ∃ b ∈ recent shortWindow (byTime snapshots),
      a.height = b.height ∧ a.time < b.time := by
  refine exists_pair_of_seconds (Int.not_le.1 fun hs => ?_)
  rw [no_quote_without_data rule config snapshots targets hs] at h
  simp at h

/-- Enough data for the 30-minute inflow is always enough for the 24-hour one, so one rule covers both. -/
theorem short_data_is_long_data (snapshots : List Snapshot) :
    seconds (pairs shortWindow (byTime snapshots)) ≤ seconds (pairs longWindow (byTime snapshots)) := by
  refine seconds_mono ?_ (by decide)
  have := List.pairwise_mergeSort (le := fun a b : Snapshot => decide (a.time ≤ b.time))
    (by simp; omega) (by simp; omega) snapshots
  exact this.imp (by simp)

/-- More transactions in the latest snapshot never lower a quote, for waits up to 288 blocks. -/
theorem more_waiting_never_cheaper (config : Config) (earlier : List Snapshot) (latest : Snapshot)
    (extra : List (Int × Nat)) (sorted : (earlier ++ [latest]).Pairwise (·.time ≤ ·.time)) (targets : List Target)
    (ht : ∀ t ∈ targets, 0 ≤ t.blocks ∧ t.blocks ≤ 288) :
    Each CostsAtMost (quotes comparedLevel config (earlier ++ [latest]) targets)
      (quotes comparedLevel config (earlier ++ [latest.plus extra]) targets) := by
  have same : ∀ {l : List Snapshot}, l.Pairwise (·.time ≤ ·.time) → byTime l = l := fun h =>
    List.mergeSort_of_pairwise (h.imp (by simp))
  have sorted' : (earlier ++ [latest.plus extra]).Pairwise (·.time ≤ ·.time) := by
    simpa [List.pairwise_append, Snapshot.plus] using sorted
  have rest : Each (fun t u => Surer u t) targets targets := by
    induction targets with
    | nil => trivial
    | cons t l ih => exact ⟨⟨rfl, Nat.le_refl _, ht t (by simp)⟩, ih fun u hu => ht u (by simp [hu])⟩
  unfold quotes
  rw [same sorted, same sorted']
  cases hs : state config.floor (earlier ++ [latest]) with
  | none =>
    rw [state_plus_none extra hs]
    exact Each.refl costsAtMost_refl _
  | some s =>
    obtain ⟨s', hs', hle⟩ := state_plus extra hs
    rw [hs']
    exact answer_mono (state_sound hs) (state_sound hs') hle rest

/-! ## What is false

Small counterexamples, at one or a few levels. -/

/-- The final step is needed: with nothing waiting and 8 million units arriving per ten minutes, bucket 1000 is enough for
3 blocks but not for 6, at 5% confidence. The step then quotes bucket 1000 for 6 blocks too, where it does not fit. -/
theorem longer_wait_can_cost_more_before_the_final_step :
    let s : State := ⟨[0], [8000000], [8000000]⟩
    ([⟨3, 6⟩, ⟨6, 10⟩].map (blended comparedLevel 1000 s) = [1000, 1001]) ∧
      answer comparedLevel ⟨1000, 1000⟩ (some s) [⟨3, 6⟩, ⟨6, 10⟩] = [some 1000, some 1000] ∧
      ¬ Fits s.waiting s.short 6 10 1000 := by unfold Fits; decide +kernel

/-- Beyond 288 blocks, more confidence can cost less: at 320 blocks, expecting 300 instead of 320 blocks lowers the
quote from bucket 1000 to about 999.5. -/
theorem more_confidence_can_cost_less_at_320_blocks :
    let s : State := ⟨[0], [0], [4000000]⟩
    answer comparedLevel ⟨1000, 1000⟩ (some s) [⟨320, 320⟩] = [some 1000] ∧
      answer comparedLevel ⟨1000, 1000⟩ (some s) [⟨320, 300⟩] = [some (80960 / 81)] := by decide +kernel

/-- "No quote when no level fits" holds for one level, not for the blend: here no level fits the 30-minute inflow, and
the blend still quotes, because it averages "none" as if it were bucket 1001. -/
theorem a_quote_can_hide_that_nothing_fits :
    let s : State := ⟨List.replicate 101 0, 8000000 :: List.replicate 100 0, List.replicate 101 0⟩
    comparedLevel 900 s.waiting s.short 72 72 = topBucket + 1 ∧
      answer comparedLevel ⟨900, 1000⟩ (some s) [⟨72, 72⟩] = [some (3701 / 4)] := by decide +kernel

/-- More transactions in an earlier snapshot can lower a quote, because less then seems to have arrived since. -/
theorem more_waiting_earlier_can_cost_less :
    let config : Config := ⟨1000, 1000⟩
    let latest : Snapshot := ⟨1, 600000, [(1000, 3000000)]⟩
    quotes comparedLevel config [⟨1, 0, []⟩, latest] [⟨3, 1⟩] = [none] ∧
      quotes comparedLevel config [⟨1, 0, [(1000, 3000000)]⟩, latest] [⟨3, 1⟩] = [some 1000] := by
  have sorted : ∀ b, byTime [⟨1, 0, b⟩, ⟨1, 600000, [(1000, 3000000)]⟩] = [⟨1, 0, b⟩, ⟨1, 600000, [(1000, 3000000)]⟩] :=
    fun b => List.mergeSort_of_pairwise (by simp)
  simp only [quotes, sorted]
  decide +kernel

/-- Where no block is expected, Block's simulation answers bucket 0 whatever is waiting, so there it is cheaper to be
more certain. No default wait, and no custom one from 3 blocks up, expects so few. -/
theorem no_expected_block_is_bucket_0 (floor : Int) (waiting inflow : List Rat) (blocks : Nat) :
    simulatedLevel floor waiting inflow blocks 0 = 0 := rfl

end Augur
