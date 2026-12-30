event e: int;
machine Main { var t: int; start state S { entry { assert t == 2; } on e do (x: int) { } } }
init-condition forall (m: Main) :: m.t == 2;
test tc [main=Main]: {Main};
