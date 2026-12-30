enum E { A = 5, B = 2, C = 9 }
machine Main { var e: E; var m: map[E, int]; start state S { entry { assert false, format("{0} {1} {2} {3}", e, e to int, e == A, default(E) to int); } } }
test tc [main=Main]: {Main};
