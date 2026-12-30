machine Main { start state S { entry { var a: int; if (true) if (false) a = 1; else a = 2; assert false, format("{0}", a); } } }
test tc [main=Main]: {Main};
