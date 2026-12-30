event e: int;
machine C { start state S { on e do (x: int) { } } }
machine Main { start state S { entry { var c: C; c = new C(); send c, e, 1; } } }
spec Sp observes e { start state S { on e do (x: int) { assert false, "spec"; } } }
module B = assert Sp in {C};
test tc [main=Main]: (union B, {Main});
test tc2 [main=Main]: assert Sp in (union B, {Main});
