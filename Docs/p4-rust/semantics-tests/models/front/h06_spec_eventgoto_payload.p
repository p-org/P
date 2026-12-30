event e: int;
machine Main { start state S { entry { send this, e, 3; } on e do { } } }
spec Sp observes e { var c: int; start state S { on e goto T with (x: int) { c = x + 1; } } state T { entry (x: int) { assert false, format("T {0} {1}", x, c); } } }
test tc [main=Main]: assert Sp in {Main};
