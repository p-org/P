event e: int;
interface I() receives e; interface J() receives e;
machine C { start state S { entry { } on e do (x: int) { assert x == 1; } } }
machine Main { start state S { entry { var c: machine; c = new I(); send c, e, 1; c = new J(); send c, e, 2; } } }
spec Sp observes e { start state S { on e do (x: int) { assert x == 1, "spec"; } } }
test tc [main=Main]: {Main, C -> I, C -> J};
