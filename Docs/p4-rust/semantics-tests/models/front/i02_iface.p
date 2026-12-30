event e: int; event f;
interface I(int) receives e;
machine C receives e, f; { start state S { entry (n: int) { assert n == 5, "n"; } on e do (x: int) { assert false, "C"; } on f do {assert false, "f"; } } }
machine Main { start state S { entry { var c: I; c = new I(5); send c, e, 1; } } }
test tc [main=Main]: {Main, C -> I};
