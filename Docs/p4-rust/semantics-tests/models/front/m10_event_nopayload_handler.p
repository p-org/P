event e; event f: int;
machine Main { start state S { entry { send this, e; send this, f, 2; } on e do (x: int) { } on f do { assert false, "f"; } } }
test tc [main=Main]: {Main};
