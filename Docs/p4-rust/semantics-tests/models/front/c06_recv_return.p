event e: int;
machine Main { var x: int; start state S { entry { send this, e, 4; x = f(); assert false, format("after {0}", x); } on e do (y: int) { } }
 fun f(): int { var r: int; r = 1; receive { case e: (y: int) { return y; } } return 99; } }
test tc [main=Main]: {Main};
