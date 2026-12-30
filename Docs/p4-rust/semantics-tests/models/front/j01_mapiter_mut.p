machine Main { start state S { entry { var m: map[int,int]; var k: int; var n: int; var s: seq[int]; var st: set[int];
 m[1] = 1; m[2] = 2; m[3] = 3;
 foreach (k in keys(m)) { m -= (k); n = n + 1; if (k < 3) { m[k+10] = 1; } }
 s += (0, 1); s += (1, 2); s += (2, 3); foreach (k in s) { if (sizeof(s) < 6) { s += (sizeof(s), k); } n = n + 10; }
 st += (1); st += (2); foreach (k in st) { st += (k+5); n = n + 100; }
 assert false, format("{0} {1} {2} {3}", n, m, s, st); } } }
test tc [main=Main]: {Main};
