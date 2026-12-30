event eA; event eB; event eC;
machine C { var n: int; start state S { on eA do { n = n + 1; } on eB do { if (n == 0) assert false, "REPLACEMENT bug"; assert false, "ORIGINAL bug"; } } }
machine A { start state S { entry (c: machine) { send c, eA; } } }
machine B { start state S { entry (c: machine) { send c, eB; } } }
machine Main { start state S { entry { var c: machine; c = new C(); new A(c); new B(c); } } }
test tc [main=Main]: { Main, A, B, C };
