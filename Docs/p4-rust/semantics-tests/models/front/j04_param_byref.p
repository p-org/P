machine Main { start state S { entry { var a: seq[int]; f(a); a += (0, 3); g(a); assert false, format("{0}", a); } } fun f(x: seq[int]) { x += (0, 7); } }
fun g(x: seq[int]) { x += (0, 7); }
test tc [main=Main]: {Main};
