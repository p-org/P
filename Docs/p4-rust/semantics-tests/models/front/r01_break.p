event e: int;
machine Main { var t: int; start state S { entry { var i: int; i = 0; while (i < 3) { i = i + 1; send this, e, i; receive { case e: (v: int) { t = t + v; if (v == 2) { break; } t = t + 100; } } } assert false, format("{0} {1}", t, i); } } }
test tc [main=Main]: {Main};
