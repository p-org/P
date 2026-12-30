machine Main { start state S { entry { var a: int; a = f(); assert false, format("{0}", a); } } fun f(): int { if (false) { assert false; } else { return 3; } } }
test tc [main=Main]: {Main};
