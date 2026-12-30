event eA: int;
interface I2() receives eA;
machine H receives eA; { start state S { entry { send this, eA, 1; } ignore eA; } }
machine Main { start state S { entry { new H(); assert false, "reached"; } } }
module A = rename H to I2 in { Main, H };
test tc [main=Main]: A;
