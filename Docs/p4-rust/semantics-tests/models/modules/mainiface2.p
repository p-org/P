event eA: int;
interface I1() receives eA;
spec SA observes eA { start state S { on eA do (x: int) { assert false, "observed"; } } }
machine Main { start state S { entry { send this, eA, 1; } ignore eA; } }
test tc [main=Main]: assert SA in { Main -> I1 };
