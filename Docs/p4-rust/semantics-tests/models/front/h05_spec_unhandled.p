event e; event r: int;
machine Main { start state S { entry { send this, e; } on e do { } } }
spec Sp observes e { start state S { } }
test tc [main=Main]: assert Sp in {Main};
