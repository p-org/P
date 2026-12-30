event e: int;
machine C { start state S { entry { assert false, "C"; } } }
machine Main { start state S { entry { new C(); } } }
machine Main2 { start state S { entry { new C(); new Main(); } } }
module A = (hidei C in {Main, C});
test tc [main=Main2]: (union A, {Main2});
test tc2 [main=Main]: A;
