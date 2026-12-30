machine Main { start state S { entry { var s: seq[int]; var k: int; k = 42; foreach (k in s) { } assert k == 42, "k"; s += (0, 1); s += (1, 2); foreach (k in s) { k = k + 10; } assert false, format("{0}", k); } } }
test tc [main=Main]: {Main};
