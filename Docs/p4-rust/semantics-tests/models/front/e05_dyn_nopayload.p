event f: int;
machine Main { start state S { entry { var ev: event; ev = f; send this, ev; } on f do (x: int) { assert false, format("{0}", x + 1); } } }
test tc [main=Main]: {Main};
