event e: int;
machine Main { var x: int; start state S { entry { var i: int; send this, e, 4; send this, e, 5; send this, e, 6;
  while (i < 3) { i = i + 1; receive { case e: (y: int) { if (y == 5) { continue; } x = x + y; } } x = x + 100; }
  assert false, format("after {0} {1}", x, i); } on e do (y: int) { } } }
test tc [main=Main]: {Main};
