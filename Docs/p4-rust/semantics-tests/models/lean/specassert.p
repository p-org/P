event e: int;
spec Sp observes e { start state S { on e do (x: int) { assert x == 0; } } }
machine Main { start state S { entry { send this, e, 5; } on e do (x: int) { } } }
test tc [main=Main]: assert Sp in {Main};
