/-! NOT PROVED. The decimal work around the model: floating point logarithms, exponentials and Poisson sums.
Nothing in `Model.lean` or the theorems depends on this file. Only the program does. -/

namespace Augur.Decimal

/-- Nearest whole number, ties to even. -/
def roundEven (x : Float) : Float :=
  let below := x.floor
  let rest := x - below
  if rest < 0.5 || (rest == 0.5 && (below / 2).floor * 2 == below) then below else below + 1

/-- The bucket of a transaction, from its weight and its fee in satoshis. -/
def bucket (weight fee : Nat) : Int :=
  (roundEven ((fee.toFloat * 4 / weight.toFloat).log * 100)).toInt32.toInt

/-- The lowest bucket that is not below a fee rate. -/
def floorBucket (feeRate : Float) : Int := (feeRate.log * 100).ceil.toInt32.toInt

/-- The highest level quoted: Block quotes nothing above 22027 sat/vB. -/
def ceilingLevel : Rat :=
  let (fraction, exponent) := ((22027 : Float).log * 100).frExp
  ((fraction.scaleB 53).toInt64.toInt : Rat) * (2 : Rat) ^ (exponent - 53)

/-- The fee rate of a level in sat/vB, with twelve decimals. -/
def feeRate (level : Rat) : String :=
  let digits := (((level.num.toFloat / level.den.toFloat / 100).exp * 1e12).round.toUInt64.toNat)
  let decimals := toString (digits % 10 ^ 12)
  s!"{digits / 10 ^ 12}.{"".pushn '0' (12 - decimals.length)}{decimals}"

/-- The most blocks, below `4 * blocks`, that arrive with at least the given probability when `blocks` are expected on
average. Used for custom waits, and to check the table in `Model.lean`. -/
def expected (blocks : Rat) (probability : Float) : Nat := Id.run do
  let mean := blocks.num.toFloat / blocks.den.toFloat
  let mut exactly := (-mean).exp
  let mut atLeast := 1.0
  let mut best := 0
  for count in [0:(4 * blocks).floor.toNat] do
    if atLeast ≥ probability then best := count
    atLeast := atLeast - exactly
    exactly := exactly * mean / (count + 1).toFloat
  return best

end Augur.Decimal
