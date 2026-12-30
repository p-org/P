enum E { A = -1, B = 2 }
machine Main { var e: E; start state S { entry { var i: int; i = 2; e = i to E; assert e == B, "b"; i = 7; e = i to E; assert false, format("{0}", e); } } }
test tc [main=Main]: {Main};
