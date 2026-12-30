machine Main { var n: int; var a: map[int,int]; start state S { entry { var t: (int, int, int);
 a[f(1)] = f(2) ; t = (f(3), f(4), f(5)); a += (f(6), f(7)); assert false, format("{0} {1} {2} {3} {4}", n, a, t, f(8) + f(9), n); } }
 fun f(x: int): int { n = (n * 10 + x) % 100000000; return x; } }
test tc [main=Main]: {Main};
