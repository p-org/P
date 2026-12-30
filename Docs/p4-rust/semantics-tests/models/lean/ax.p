event e: int;
fun f(x: int): int;
axiom forall (x: int) :: f(x) > f(x);
machine Main { var t: int; start state S { entry { assert false; } on e do (x: int) { } } }
test tc [main=Main]: {Main};
