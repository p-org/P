event e: int;
machine Main { start state S { entry { send this, e, 1; } on e do (x: int) { } } }
spec Sp observes e { var c: int; start state S { on e do (x: int) { c = c+1; assert c < 2, "spec"; } } }
test tc [main=Main]: assert Sp, Sp in {Main};
