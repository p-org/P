event e1; event e2;
spec Sp observes e1, e2 {
  var seen2: bool;
  start state S { on e2 do { seen2 = true; } on e1 do { assume !seen2; assert false, "e1 before e2"; } }
}
machine A { start state S { entry { announce e1; } } }
machine B { start state S { entry { announce e2; } } }
machine Main { start state S { entry { new B(); new A(); } } }
test tc [main=Main]: assert Sp in { Main, A, B };
