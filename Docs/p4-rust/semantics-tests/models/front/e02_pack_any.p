event f: any;
machine Main { start state S { entry { send this, f, 1, 2; } on f do (x: any) { assert false, format("{0}", x); } } }
test tc [main=Main]: {Main};
