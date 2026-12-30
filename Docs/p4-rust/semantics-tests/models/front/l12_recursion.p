machine Main { start state S { entry { assert false, format("{0} {1}", f(10), g(5)); } } fun f(n: int): int { var k: int; k = n; if (n == 0) { return 0; } n = f(n - 1); return n + k; } }
fun g(n: int): int { if (n == 0) return 1; return n * g(n-1); }
test tc [main=Main]: {Main};
