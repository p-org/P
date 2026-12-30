type Ft;
fun ff(x: int): int;
machine Main { start state S { entry { var a: int; a = ff(3); assert false, format("{0}", a); } } }
test tc [main=Main]: {Main};
