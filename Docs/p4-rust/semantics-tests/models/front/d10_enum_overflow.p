enum E { A = 1, B = 2 }
machine Main { var e: E; start state S { entry { var i: int; i = 7; e = i to E; assert false, format("{0} {1}", e, e to int); } } }
test tc [main=Main]: {Main};
