enum E { B = 2, A = 1 }
machine Main { start state S { entry { var s: set[E]; var m: map[string,int]; var t: set[int]; t += (1); t += (0-1); t += (0-5); s += (B); s += (A); m["b"] = 1; m["a"] = 2; m["B"] = 3; assert false, format("{0} {1} {2} {3}", s, keys(m), values(m), t); } } }
test tc [main=Main]: {Main};
