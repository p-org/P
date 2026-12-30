event f: (a: int, b: int);
machine Main { start state S { entry { var ev: event; ev = f; send this, ev, 1; } on f do (x: (a: int, b: int)) { assert false, format("{0}", x.b); } } }
test tc [main=Main]: {Main};
