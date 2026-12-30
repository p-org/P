event e: int;
machine Main { start state T {} state S { entry { } } state A { entry { assert stateOf(this) == 0, "zero"; } } }
test tc [main=Main]: {Main};
