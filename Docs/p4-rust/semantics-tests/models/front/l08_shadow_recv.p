event e: int;
machine Main { var y: int; start state S { entry { var x: int; x = 3; y = 4; send this, e, 1; receive { case e: (x: int) { var y: int; y = 9; x = 7; } } assert false, format("{0} {1}", x, y); } } }
test tc [main=Main]: {Main};
