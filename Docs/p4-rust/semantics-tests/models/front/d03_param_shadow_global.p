param n: int;
machine Main { var n: int; start state S { entry { assert false, format("n {0} {1}", n, h()); } } fun h(): int { return n; } }
fun k(): int { return n; }
test param (n in [5, 6]) tc [main=Main]: {Main};
