event x; event y: machine; event bad;
machine C { start state S { } }
machine D { var mine: machine; var s: set[machine];
  start state S { on x do { mine = new C(); }
    on y do (o: machine) { var m: machine; if (mine != null) { s += (o); s += (mine); foreach (m in s) { if (m == mine) { announce bad; } break; } } } } }
machine A { start state S { entry (d: machine) { var c: machine; send d, x; c = new C(); send d, y, c; } } }
machine Main { start state S { entry { var d: machine; d = new D(); new A(d); } } }
spec Mid observes bad { start state S { on bad do { assert false, "own machine came first"; } } }
test tc [main=Main]: assert Mid in { Main, A, C, D };
