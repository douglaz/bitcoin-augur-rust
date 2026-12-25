/-! What a quote is: the rules of Block's Augur 0.3.3, in exact fractions.

A fee level is a bucket number `b`, worth `exp (b / 100)` sat/vB. Weights are listed from the highest level to the lowest:
position `i` holds bucket `topBucket - i`. Logarithms and exponentials are not here but in `Decimal.lean`. -/

namespace Augur

structure Snapshot where
  height : Int
  /-- Milliseconds. -/
  time : Int
  /-- Bucket number and weight. A bucket may appear more than once. -/
  buckets : List (Int × Nat)

structure Config where
  /-- Lowest bucket that is counted and quoted. -/
  floor : Int
  /-- Highest level that is quoted. It is a little above `topBucket`, and below `topBucket + 1`. -/
  ceiling : Rat

/-- A wait to quote for, and how many blocks to expect in it at one confidence. -/
structure Target where
  blocks : Rat
  expected : Nat
deriving DecidableEq

/-- The highest bucket. Higher fee rates are counted here. -/
def topBucket : Int := 1000

/-- Weight units in one block. -/
def blockRoom : Rat := 4000000

/-! ## Expected blocks -/

def confidences : List String := ["5%", "20%", "50%", "80%", "95%"]

/-- The 55 inputs: for each wait, the most blocks that arrive with at least each confidence. -/
def expectedBlocks : List (Nat × List Nat) := [
  (3, [6, 4, 3, 2, 1]),
  (6, [10, 8, 6, 4, 2]),
  (9, [14, 11, 9, 6, 4]),
  (12, [18, 15, 12, 9, 7]),
  (18, [25, 22, 18, 14, 11]),
  (24, [32, 28, 24, 20, 16]),
  (36, [46, 41, 36, 31, 26]),
  (48, [60, 54, 48, 42, 37]),
  (72, [86, 79, 72, 65, 58]),
  (96, [112, 104, 96, 88, 80]),
  (144, [164, 154, 144, 134, 125])]

/-- The default waits at confidence number `i`. -/
def defaultTargets (i : Nat) : List Target :=
  expectedBlocks.map fun (blocks, expected) => ⟨blocks, expected.getD i 0⟩

/-! ## Snapshots to weights and inflow -/

def size (floor : Int) : Nat := (topBucket - floor + 1).toNat

/-- Weight per position. Buckets below the floor are dropped, those above the top are counted in the top one. -/
def weights (floor : Int) (s : Snapshot) : List Nat :=
  (s.buckets.foldl (init := Array.replicate (size floor) 0) fun all (bucket, weight) =>
    if bucket < floor then all else all.modify (topBucket - min bucket topBucket).toNat (· + weight)).toList

/-- The snapshots no older than `window` before the latest one. -/
def recent (window : Int) (ordered : List Snapshot) : List Snapshot :=
  match ordered.getLast? with
  | none => []
  | some latest => ordered.filter fun s => latest.time - window ≤ s.time

/-- The first and the last recent snapshot of each block height. -/
def pairs (window : Int) (ordered : List Snapshot) : List (Snapshot × Snapshot) :=
  (ordered.map (·.height)).eraseDups.filterMap fun height =>
    let same := (recent window ordered).filter (·.height = height)
    same.head?.bind fun first => same.getLast?.map fun last => (first, last)

/-- Whole seconds between first and last, summed over the heights. -/
def seconds (pairs : List (Snapshot × Snapshot)) : Int :=
  (pairs.map fun pair => pair.2.time - pair.1.time).sum / 1000

/-- Weight that was added between first and last, summed over the heights. A bucket that shrank counts as zero. -/
def added (floor : Int) (pairs : List (Snapshot × Snapshot)) : List Nat :=
  pairs.foldr (init := List.replicate (size floor) 0) fun (first, last) total =>
    List.zipWith (· + ·) (List.zipWith (· - ·) (weights floor last) (weights floor first)) total

/-- Weight arriving in ten minutes. None without a whole second of observation: Block divides by zero there, and no
level survives the simulation. -/
def inflow (floor window : Int) (ordered : List Snapshot) : Option (List Rat) :=
  let pairs := pairs window ordered
  if seconds pairs ≤ 0 then none
  else some ((added floor pairs).map fun (weight : Nat) => (weight : Rat) * (600 / (seconds pairs : Rat)))

def shortWindow : Int := 30 * 60 * 1000
def longWindow : Int := 24 * 60 * 60 * 1000

structure State where
  /-- What waits now, plus half of the short inflow. -/
  waiting : List Rat
  short : List Rat
  long : List Rat

/-- Everything a quote depends on. `ordered` is sorted by time. -/
def state (floor : Int) (ordered : List Snapshot) : Option State :=
  ordered.getLast?.bind fun latest =>
  (inflow floor shortWindow ordered).bind fun short =>
  (inflow floor longWindow ordered).map fun long =>
    { waiting := List.zipWith (fun (weight : Nat) arriving => (weight : Rat) + arriving / 2) (weights floor latest) short
      short, long }

/-! ## One level, as Block computes it: mine block by block -/

/-- Mine one block with `room`, highest fee first. Returns what is left. -/
def mine : List Rat → Rat → List Rat
  | [], _ => []
  | weight :: rest, room => (weight - min weight room) :: mine rest (room - min weight room)

/-- `n` times, add `share` and mine a block. -/
def simulate (share : List Rat) : Nat → List Rat → List Rat
  | 0, waiting => waiting
  | n + 1, waiting => mine (List.zipWith (· + ·) (simulate share n waiting) share) blockRoom

/-- The bucket before the first one with something left. `topBucket + 1` means that no level is enough. -/
def lowestCleared (floor : Int) (left : List Rat) : Int :=
  match left.findIdx? (· ≠ 0) with
  | none => floor
  | some 0 => topBucket + 1
  | some (i + 1) => topBucket - i

/-- How a level is chosen from what waits, the inflow per ten minutes, the wait in blocks and the expected blocks. -/
abbrev Rule := (floor : Int) → (waiting inflow : List Rat) → (blocks expected : Nat) → Int

/-- Block's rule. Where it expects no block it answers bucket 0. -/
def simulatedLevel : Rule := fun floor waiting inflow blocks expected =>
  if expected = 0 then 0
  else lowestCleared floor (simulate (inflow.map (· * ((blocks : Rat) / (expected : Rat)))) expected waiting)

/-! ## One level, by a single comparison -/

/-- How many positions, from the highest fee down, fit in `room` together with their arrivals. -/
def fitting (blocks : Rat) : List Rat → List Rat → Rat → Nat
  | weight :: waiting, arriving :: inflow, room =>
    let need := weight + blocks * arriving
    if need ≤ room then fitting blocks waiting inflow (room - need) + 1 else 0
  | _, _, _ => 0

/-- The rule the program runs. `Theorems.lean` proves that it equals `simulatedLevel` when a block is expected. -/
def comparedLevel : Rule := fun _ waiting inflow blocks expected =>
  topBucket + 1 - fitting blocks waiting inflow (expected * blockRoom)

/-! ## From levels to quotes -/

/-- How much the 24-hour inflow counts against the 30-minute one. -/
def longShare (blocks : Rat) : Rat := 1 - (1 - blocks / 144) ^ 2

/-- The short and the long level, averaged by `longShare`. -/
def blended (rule : Rule) (floor : Int) (s : State) (target : Target) : Rat :=
  let blocks := target.blocks.floor.toNat
  rule floor s.waiting s.short blocks target.expected * (1 - longShare target.blocks) +
    rule floor s.waiting s.long blocks target.expected * longShare target.blocks

/-- The final step: replace a level above the one before it, starting from `previous`. -/
def neverAbove (previous : Rat) : List Rat → List Rat
  | [] => []
  | level :: rest => min level previous :: neverAbove (min level previous) rest

def neverRising : List Rat → List Rat
  | [] => []
  | level :: rest => level :: neverAbove level rest

/-- The quotes at one confidence, for waits in ascending order. `none` is no quote. -/
def answer (rule : Rule) (config : Config) (s : Option State) (targets : List Target) : List (Option Rat) :=
  match s with
  | none => targets.map fun _ => none
  | some s => (neverRising (targets.map (blended rule config.floor s))).map fun level =>
    if level ≤ config.ceiling then some level else none

def byTime (snapshots : List Snapshot) : List Snapshot := snapshots.mergeSort (·.time ≤ ·.time)

def quotes (rule : Rule) (config : Config) (snapshots : List Snapshot) (targets : List Target) : List (Option Rat) :=
  answer rule config (state config.floor (byTime snapshots)) targets

/-- What the program prints: the quotes at each confidence. -/
def quoteTable (config : Config) (snapshots : List Snapshot) (columns : List (List Target)) : List (List (Option Rat)) :=
  let s := state config.floor (byTime snapshots)
  columns.map (answer comparedLevel config s)

end Augur
