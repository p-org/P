event e: int;
machine C receives e; sends; { start state S { on e do (x: int) { } } }
machine Main receives; sends e; { start state S { entry { var c: C; c = new C(); send c, e, 1; } } }
module A = (hidee e in {Main, C});
spec Sp observes e { start state S { on e do (x: int) { assert false, "spec"; } } }
test tc2 [main=Main]: assert Sp in A;
test tc3 [main=Main]: (hidee e in (assert Sp in {Main, C}));
