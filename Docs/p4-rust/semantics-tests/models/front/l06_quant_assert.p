event e: int;
machine Main { start state S { entry { send this, e, 1; assert forall (x: e) :: x.payload > 5, "forall"; } on e do (x: int) { } } }
test tc [main=Main]: {Main};
