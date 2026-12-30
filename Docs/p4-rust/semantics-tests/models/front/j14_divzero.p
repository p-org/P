machine Main { start state S { entry { var z: int; assert false, format("{0}", 1/z); } } }
test tc [main=Main]: {Main};
