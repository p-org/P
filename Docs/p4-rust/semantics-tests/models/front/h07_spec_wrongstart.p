event e: int;
machine Main { start state S { entry { send this, e, 3; } on e do { } } }
spec Sp observes e { var c: int; start state S { entry (x: int) { c = x + 1; } on e do {assert false, "x";} } }
test tc [main=Main]: assert Sp in {Main};
