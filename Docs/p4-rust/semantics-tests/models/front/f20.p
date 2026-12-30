event e1; event e2; event e3;
machine C { start state S { ignore e1, e2, e3; } }
machine A { start state S { entry (c: machine) { send c, e1; send c, e2; } } }
machine B { start state S { entry (c: machine) { send c, e3; } } }
machine Main { start state S { entry { var c: machine; c = new C(); new A(c); new B(c); } } }
spec Mid observes e1, e2, e3 {
  start state S { on e1 goto Got1; ignore e2, e3; }
  state Got1 { on e2 goto Done; on e3 goto Between; }
  state Between { on e2 do { assert false, "e1 e3 e2 seen"; } }
  state Done { ignore e3; }
}
test tcMid [main=Main]: assert Mid in { Main, A, B, C };
