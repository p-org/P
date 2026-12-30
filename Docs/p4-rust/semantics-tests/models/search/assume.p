event e1; event e2;
spec Sp observes e1, e2 {
  var seen1: bool;
  start state S { on e1 do { seen1 = true; } on e2 do { assume seen1; assert false, "e1 before e2"; } }
}
machine A { start state S { entry { announce e1; } } }
machine B { start state S { entry { announce e2; } } }
machine Main { start state S { entry { new B(); new A(); } } }
test tc [main=Main]: assert Sp in { Main, A, B };
