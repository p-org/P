event eA: int; event eB: int;
spec SA observes eA { start state S { on eA do (x: int) { assert x != 2, "saw B's eA"; } } }
machine B { start state S { entry { announce eA, 2; send this, eA, 2; } ignore eA; } }
machine Main { start state S { entry { new B(); send this, eA, 1; } ignore eA; } }
module A = { Main };
module BB = { B };
test tcA [main=Main]: union (assert SA in A), BB;
test tcAll [main=Main]: assert SA in (union A, BB);
