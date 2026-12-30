event e: int; event f;
interface I(int) receives e;
machine C receives e, f; { start state S { entry (n: int) { assert n == 5, "n"; } on e do (x: int) { } on f do {assert false, "f"; } } }
machine Main { start state S { entry { var c: machine; c = new I(5); send c, f; } } }
test tc [main=Main]: {Main, C -> I};
