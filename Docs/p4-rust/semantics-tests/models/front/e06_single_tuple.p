event f: (int,);
machine Main { start state S { entry { send this, f, (3,); } on f do (x: int) { assert false, format("{0}", x + 1); } } }
test tc [main=Main]: {Main};
