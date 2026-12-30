machine Main { start state S { entry { var a: int; a = f(0); assert false, format("{0}", a); } } fun f(n: int): int { while (true) { n = n + 1; if (n > 3) return n; } } }
test tc [main=Main]: {Main};
