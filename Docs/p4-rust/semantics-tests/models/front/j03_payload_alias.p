event e: seq[int];
machine C { var q: seq[int]; start state S { on e do (s: seq[int]) { q = s; q += (0, 50); assert false, format("{0} {1}", q, s); } } }
machine Main { var s: seq[int]; start state S { entry { var c: machine; c = new C(); s += (0, 1); send c, e, s; s += (0, 2); } } }
test tc [main=Main]: {Main, C};
