machine Main { start state S { entry { var s: seq[int]; s[0] = 5; assert false, format("{0}", s); } } }
test tc [main=Main]: {Main};
