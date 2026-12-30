event e: int;
machine C { start state S { on e do (x: int) { assert false, "C"; } } }
machine D { start state S { on e do (x: int) { assert false, "D"; } } }
machine Main { start state S { entry { var c: machine; c = new C(); send c, e, 1; } } }
module M1 = (rename C to D in {Main, C});
test tc [main=Main]: M1;
test tc2 [main=Main]: (union (rename C to D in {Main}), {D, C});
test tc3 [main=Main]: {Main, D -> C};
