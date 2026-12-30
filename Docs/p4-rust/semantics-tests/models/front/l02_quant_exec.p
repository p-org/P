machine Main { start state S { entry { var a: int; if (forall (x: int) :: x == x) { a = 1; } assert false, format("{0}", a); } } }
test tc [main=Main]: {Main};
