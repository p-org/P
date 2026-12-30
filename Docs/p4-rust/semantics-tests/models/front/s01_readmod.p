machine Main { var n: int; var s: seq[int]; start state S { entry { var a: int; n = 1; n = n + f(); a = n; n = 1; n = f() + n; s += (0, 1); s += (1, 2); s[g()] = 9; assert false, format("{0} {1} {2}", a, n, s); } }
 fun f(): int { n = 10; return 100; } fun g(): int { s -= (0); return 0; } }
test tc [main=Main]: {Main};
