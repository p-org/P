event e; event i1; event late;
machine C { start state S { on null do { announce i1; goto T; } on e goto Z; } state Z { ignore e; } state T { on e do { announce late; } } }
machine A { start state S { entry (c: machine) { send c, e; } } }
machine Main { start state S { entry { var c: machine; c = new C(); new A(c); } } }
spec Mid observes e, i1, late {
  start state S { on e goto Got; ignore i1, late; }
  state Got { on i1 do { assert false, "e then i1 seen"; } ignore late; }
}
test tc [main=Main]: assert Mid in { Main, A, C };
