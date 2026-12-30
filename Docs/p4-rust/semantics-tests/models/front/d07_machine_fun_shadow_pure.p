pure f(x: int): int = x + 100;
machine Main { start state S { entry { var a: int; a = f(1); assert false, format("{0}", a); } } fun f(x: int): int { return x + 1; } }
test tc [main=Main]: {Main};
