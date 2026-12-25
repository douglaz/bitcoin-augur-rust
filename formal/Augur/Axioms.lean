import Augur.Theorems
import Lean.Util.CollectAxioms
import Lean.Elab.Command

/-! Prints the axioms of every theorem during the build, and fails the build when anything in this package uses more
than Lean's three standard ones. -/

open Lean Elab Command

run_cmd do
  let env ← getEnv
  let mut lines := #[]
  for (name, info) in env.constants.map₁.toList do
    let some index := env.getModuleIdxFor? name | continue
    unless (`Augur).isPrefixOf env.header.moduleNames[index.toNat]! do continue
    let axioms := (← liftCoreM (collectAxioms name)).qsort (·.toString < ·.toString)
    for used in axioms do
      unless [``propext, ``Classical.choice, ``Quot.sound].contains used do
        throwError "{name} depends on {used}"
    if info matches .thmInfo _ then
      unless name.isInternalDetail do lines := lines.push s!"{name}: {axioms.toList}"
  logInfo m!"{lines.size} theorems\n{"\n".intercalate (lines.qsort (· < ·)).toList}"
