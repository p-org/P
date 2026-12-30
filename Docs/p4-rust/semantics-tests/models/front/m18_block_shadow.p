fun g(x: int): int { return x; }
machine Main { var n: int; start state S { entry { var g: int; g = 1; n = g(4) + g; assert false, format("{0}", n); } } }
test tc [main=Main]: {Main};
