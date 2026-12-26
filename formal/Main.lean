import Augur.Model
import Augur.Decimal

/-! Quotes recorded histories with the model, or compares its quotes with recorded answers. Not proved: it only reads,
prints and calls `quoteTable`. -/

open Augur

structure Scenario where
  id : String
  /-- A custom wait, or 0 for the default ones. -/
  blocks : Rat
  snapshots : Array Snapshot := #[]

def natural (s : String) : Except String Nat :=
  s.toNat?.elim (.error s!"not a number: {s}") .ok

def integer (s : String) : Except String Int :=
  s.toInt?.elim (.error s!"not a number: {s}") .ok

/-- An unsigned decimal, exactly. -/
def decimal (s : String) : Except String Rat := do
  match s.splitOn "." with
  | [whole] => return (← natural whole : Nat)
  | [whole, part] => return (← natural (whole ++ part) : Nat) / (10 ^ part.length : Nat)
  | _ => .error s!"not a decimal: {s}"

/-- Reads the lines after one `S` line. -/
def readScenario (text : String) : Except String Scenario := do
  let lines := (text.splitOn "\n").filter (· ≠ "")
  let head :: rest := lines | .error "empty scenario"
  let [id, blocks] := head.splitOn "\t" | .error s!"bad scenario line: {head}"
  let mut snapshots : Array Snapshot := #[]
  let mut current : Option Snapshot := none
  for line in rest do
    match line.splitOn "\t", current with
    | ["N", height, time], _ =>
      if let some done := current then snapshots := snapshots.push done
      current := some ⟨← integer height, ← integer time, []⟩
    | ["T", weight, fee], some ⟨height, time, buckets⟩ =>
      let weight ← natural weight
      current := some ⟨height, time, (Decimal.bucket weight (← natural fee), weight) :: buckets⟩
    | ["B", bucket, weight], some ⟨height, time, buckets⟩ =>
      current := some ⟨height, time, (← integer bucket, ← natural weight) :: buckets⟩
    | _, _ => .error s!"bad line: {line}"
  if let some done := current then snapshots := snapshots.push done
  return { id, blocks := ← decimal blocks, snapshots }

def probabilities : List Float := [0.05, 0.20, 0.50, 0.80, 0.95]

def columns (blocks : Rat) : List (List Target) :=
  if blocks = 0 then (List.range probabilities.length).map defaultTargets
  else probabilities.map fun p => [⟨blocks, Decimal.expected blocks p⟩]

/-- Lines in the format of the recorded answers: floor, scenario, blocks and one fee per confidence. -/
def answerLines (floor : String) (config : Config) (s : Scenario) : List String :=
  let columns := columns s.blocks
  let table := quoteTable config s.snapshots.toList columns
  let waits := (columns.headD []).map (·.blocks.floor)
  waits.zipIdx.map fun (blocks, row) =>
    let fees := table.map fun column =>
      ((column.getD row none).map Decimal.feeRate).getD "-"
    "\t".intercalate ([floor, s.id, toString blocks] ++ fees)

/-- The quotes where no level fits the 30-minute inflow, marked with `x`. Block averages "none" with the 24-hour level
there. The Rust library gives no quote. -/
def withheldLines (floor : String) (config : Config) (s : Scenario) : List String :=
  let columns := columns s.blocks
  let table := quoteTable config s.snapshots.toList columns
  let waits := (columns.headD []).map (·.blocks.floor)
  match state config.floor (byTime s.snapshots.toList) with
  | none => []
  | some state => waits.zipIdx.filterMap fun (blocks, row) =>
    let marks := (columns.zip table).map fun (targets, quotes) =>
      let unreachable := (targets[row]?).any fun t =>
        comparedLevel config.floor state.waiting state.short t.blocks.floor.toNat t.expected = topBucket + 1
      if unreachable && (quotes.getD row none).isSome then "x" else "-"
    if marks.contains "x" then some ("\t".intercalate ([floor, s.id, toString blocks] ++ marks)) else none

/-- The lines for every scenario of a file, at both fee floors. -/
def answerFile (path : String) (lines : String → Config → Scenario → List String := answerLines) :
    IO (Array String) := do
  let text ← IO.FS.readFile path
  -- The file starts with "S\t", so the first piece is the empty text before it.
  let pieces := (("\n" ++ text).splitOn "\nS\t").drop 1
  let tasks := pieces.map fun piece => Task.spawn fun _ => do
    let scenario ← readScenario piece
    return [("1.0", 1.0), ("0.1", 0.1)].map fun (name, rate) =>
      lines name ⟨Decimal.floorBucket rate, Decimal.ceilingLevel⟩ scenario
  let results ← tasks.mapM fun task => IO.ofExcept task.get
  return ([0, 1].flatMap fun floor => results.flatMap (·.getD floor [])).toArray

def number (s : String) : Option Float :=
  (decimal s).toOption.map fun r => r.num.toFloat / r.den.toFloat

/-- Equal within one part in a thousand million, or both without a quote. -/
def sameFee (ours theirs : String) : Bool :=
  match number ours, number theirs with
  | some a, some b => (a - b).abs ≤ 1e-9 * b
  | none, none => ours = "-" && theirs = "-"
  | _, _ => false

def sameLine (ours theirs : String) : Bool :=
  let ours := ours.splitOn "\t"
  let theirs := theirs.splitOn "\t"
  ours.length = 8 && theirs.length = 8 && ours.take 3 = theirs.take 3 &&
    (List.zipWith sameFee (ours.drop 3) (theirs.drop 3)).all id

def check (scenarios answers : String) : IO UInt32 := do
  for (blocks, expected) in expectedBlocks do
    unless probabilities.map (Decimal.expected blocks) = expected do
      throw <| .userError s!"expectedBlocks is wrong for {blocks} blocks"
  let ours ← answerFile scenarios
  let theirs := (← IO.FS.lines answers).drop 1
  unless ours.size = theirs.size && ours.size > 0 do
    throw <| .userError s!"{ours.size} lines here, {theirs.size} recorded"
  let different := (ours.zip theirs).filter fun (a, b) => !sameLine a b
  for (a, b) in different.take 10 do
    IO.println s!"here     {a}\nrecorded {b}"
  IO.println s!"{ours.size} lines, {5 * ours.size} quotes, {different.size} lines differ"
  return if different.isEmpty then 0 else 1

def main : List String → IO UInt32
  | ["quote", scenarios] => do
    IO.println ("\t".intercalate (["floor", "scenario", "blocks"] ++ confidences))
    (← answerFile scenarios).forM IO.println
    return 0
  | ["withheld", scenarios] => do
    IO.println ("\t".intercalate (["floor", "scenario", "blocks"] ++ confidences))
    (← answerFile scenarios withheldLines).forM IO.println
    return 0
  | ["check", scenarios, answers] => check scenarios answers
  | _ => do
    IO.eprintln "usage: augur quote SCENARIOS | augur withheld SCENARIOS | augur check SCENARIOS ANSWERS"
    return 2
