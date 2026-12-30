event e; event r: int;
machine Main { start state S { entry { send this, e; } on e do { } } }
spec Sp observes e { var c: int; start state S { on e do { raise r, 4; } } }
test tc [main=Main]: assert Sp in {Main};
