enum E { A, B }
machine Main { start state S { entry { var A: int; A = 5; f(A); } } fun f(q: int) { var x: E; x = A; assert q == 6, format("{0} {1}", q, x); } }
test tc [main=Main]: {Main};
