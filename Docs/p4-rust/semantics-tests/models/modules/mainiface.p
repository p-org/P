event eA: int;
interface I1() receives eA; interface I2() receives eA;
spec SA observes eA { start state S { on eA do (x: int) { assert false, "observed"; } } }
machine Main { start state S { entry { send this, eA, 1; } ignore eA; } }
module A = assert SA in { Main -> I2 };
module B = { Main -> I1 };
test tcX [main=Main]: union A, B;
test tcY [main=Main]: union B, A;
