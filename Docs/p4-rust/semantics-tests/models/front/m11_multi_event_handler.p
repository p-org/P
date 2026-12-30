event e: int; event f: string;
machine Main { start state S { entry { send this, e, 1; } on e, f do (x: any) { assert false, format("{0}", x); } } }
test tc [main=Main]: {Main};
