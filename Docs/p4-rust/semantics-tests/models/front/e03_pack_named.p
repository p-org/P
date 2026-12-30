event f: (a: int, b: int);
machine Main { start state S { entry { send this, f, 1, 2; } on f do (x: (a: int, b: int)) { assert false, format("{0}", x); } } }
test tc [main=Main]: {Main};
