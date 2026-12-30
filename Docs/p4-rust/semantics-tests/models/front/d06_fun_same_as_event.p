event go: int;
fun go(x: int): int { return x + 1; }
machine Main { start state S { entry { send this, go, go(2); } on go do (y: int) { assert false, format("y {0}", y); } } }
test tc [main=Main]: {Main};
