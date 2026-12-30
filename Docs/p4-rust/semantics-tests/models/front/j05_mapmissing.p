machine Main { start state S { entry { var m: map[int, seq[int]]; m[3] += (0, 5); assert false, format("{0}", m); } } }
test tc [main=Main]: {Main};
