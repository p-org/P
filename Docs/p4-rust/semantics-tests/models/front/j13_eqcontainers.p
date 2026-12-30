machine Main { start state S { entry { var s: set[int]; var t: set[int]; var m: map[int,int]; var n: map[int,int]; var f: float; s += (1); s += (2); t += (2); t += (1); m[1] = 1; m[2] = 2; n[2] = 2; n[1] = 1; f = 0.1; assert false, format("{0} {1} {2} {3}", s == t, m == n, f + 0.2 == 0.3, 1.0/0.0 > 5.0); } } }
test tc [main=Main]: {Main};
