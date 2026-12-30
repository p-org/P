machine Main { start state S { entry { var m: map[int, (a: int, b: int)]; m[3].a = 5; assert false, format("{0}", m); } } }
test tc [main=Main]: {Main};
