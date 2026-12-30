event e: int;
machine Main { var x: int; start state S { entry { send this, e, 4; receive { case e: (y: int) { goto T; } } assert false, "cont"; } } state T { entry { assert false, "in T"; } } }
test tc [main=Main]: {Main};
