machine Main { start state S { entry { var s: seq[int]; s += (3, 1); assert false, format("{0}", s); } } }
test tc [main=Main]: {Main};
