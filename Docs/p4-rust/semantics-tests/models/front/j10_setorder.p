machine Main { start state S { entry { var s: set[int]; var k: int; var q: seq[int]; s += (5); s += (1); s += (3); s -= (5); s += (5); foreach (k in s) { q += (sizeof(q), k); } assert false, format("{0} {1} {2}", s, q, s[0]); } } }
test tc [main=Main]: {Main};
