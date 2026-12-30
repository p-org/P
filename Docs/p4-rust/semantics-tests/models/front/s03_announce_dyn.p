event e: int; event u;
machine Main { start state S { entry { var v: event; v = e; announce v, "bad"; } } }
spec Sp observes e { start state S { on e do (x: int) { assert x != 3, "x"; } } }
test tc [main=Main]: assert Sp in {Main};
