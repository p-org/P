machine Main { start state S { entry { var m: map[seq[int], int]; var k: seq[int]; k += (0, 1); m[k] = 1; k += (0, 2); m[k] = 2; assert false, format("{0} {1} {2}", m, m[k], k in m); } } }
test tc [main=Main]: {Main};
