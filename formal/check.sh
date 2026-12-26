#!/bin/sh
# Builds the proofs, compares the program with the recorded answers, and shows that three broken rules are noticed.
# Needs lake (Lean 4.35) and cargo, both in the dev shell. Changes nothing outside build folders.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
answers=$here/../bitcoin-augur/tests/reference/answers-0.3.3.tsv
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT

banned='sorry|admit|axiom|native_decide|implemented_by|extern|csimp|unsafe|opaque|skipKernelTC'
scan=0
grep -rnwE "$banned" "$here" --include='*.lean' --exclude-dir=.lake || scan=$?
# 1 means that grep read everything and found nothing.
[ $scan = 1 ] || { echo "A banned term is in the proofs, or they can't be searched." >&2; exit 1; }
echo "No banned terms."

cd "$here/.."
SCENARIOS="$work/scenarios.tsv" cargo test --quiet --locked -p bitcoin-augur --test reference -- --ignored \
  write_scenarios & scenarios=$!
(cd "$here" && lake build)
wait "$scenarios"
"$here/.lake/build/bin/augur" check "$work/scenarios.tsv" "$answers"
"$here/.lake/build/bin/augur" withheld "$work/scenarios.tsv" > "$work/withheld.tsv"
cmp "$work/withheld.tsv" "$(dirname "$answers")/withheld.tsv"
echo "The withheld quotes are the committed ones."

# broken NAME OLD NEW: with OLD replaced by NEW in the model, the program must disagree with the recorded answers.
broken() {
  mkdir -p "$work/$1/Augur"
  cp "$here/lakefile.toml" "$here/lean-toolchain" "$here/Main.lean" "$work/$1/"
  cp "$here/Augur/Decimal.lean" "$work/$1/Augur/"
  sed "s|$2|$3|" "$here/Augur/Model.lean" > "$work/$1/Augur/Model.lean"
  [ "$(diff "$here/Augur/Model.lean" "$work/$1/Augur/Model.lean" | grep -c '^>')" = 1 ] || {
    echo "$1: the rule was not found once" >&2
    return 1
  }
  (cd "$work/$1" && lake build augur) > "$work/$1/build" 2>&1 || { cat "$work/$1/build" >&2; return 1; }
  if "$work/$1/.lake/build/bin/augur" check "$work/scenarios.tsv" "$answers" > "$work/$1/out"; then
    echo "$1: broken, and nothing noticed" >&2
    return 1
  fi
  result=$(grep 'lines differ$' "$work/$1/out") || { echo "$1: the check did not finish" >&2; return 1; }
  echo "Broken $1: $result"
}
broken blend '1 - (1 - blocks / 144) ^ 2' 'blocks / 144' & blend=$!
broken buffer 'arriving / 2)' 'arriving)' & buffer=$!
broken final-step 'min level previous :: neverAbove (min level previous) rest' 'level :: neverAbove level rest' & step=$!
status=0
for job in $blend $buffer $step; do wait "$job" || status=1; done
exit $status
