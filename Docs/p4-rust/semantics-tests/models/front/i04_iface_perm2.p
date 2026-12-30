event e: int; event f;
interface I() receives e;
machine C receives e, f; { start state S { entry { assert false, "created"; } on e do (x: int) { } on f do {assert false, "f"; } } }
machine Main { start state S { entry { var c: machine; c = new C(); } } }
test tc [main=Main]: {Main, C -> I};
