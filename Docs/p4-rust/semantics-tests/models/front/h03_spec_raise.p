event e; event r: int;
machine Main { start state S { entry { send this, e; } on e do { } } }
spec Sp observes e, r { var c: int; start state S { on e do { raise r, 4; } on r do (x: int) { goto T, x; } exit { c = c + 1; } } state T { entry (x: int) { assert false, format("T {0} {1}", x, c); } } }
test tc [main=Main]: assert Sp in {Main};
