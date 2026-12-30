event eA: int;
interface I1() receives eA; interface I2() receives eA;
spec SA observes eA { start state S { on eA do (x: int) { assert false, "observed"; } } }
machine H { start state S { entry { send this, eA, 1; } ignore eA; } }
machine Main { start state S { entry { new I2(); } } }
module A = assert SA in { H -> I1 };
module B = { H -> I2, Main };
test tc [main=Main]: union A, B;
