machine Main { start state S { entry { var a: seq[seq[int]]; var b: seq[seq[int]]; var c: seq[int]; var t: (x: seq[int], y: int); var u: (x: seq[int], y: int); var m: map[int, seq[int]];
 c += (0, 1); a += (0, c); b = a; b[0] += (0, 9); c += (0, 7);
 t = (x = c, y = 1); u = t; u.x += (0, 100); u.y = 5; m[0] = c; m[0] += (0, 55); c = m[0]; m[0] -= (0);
 assert false, format("{0} {1} {2} {3} {4} {5}", a, b, c, t, u, m); } } }
test tc [main=Main]: {Main};
