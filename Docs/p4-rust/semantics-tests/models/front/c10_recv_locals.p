event e: int;
machine Main { var x: int; start state S { entry { var a: int; var i: int; a = 10; 
  while (i < 2) { i = i + 1; send this, e, i; receive { case e: (y: int) { var z: int; z = z + y; a = a + z; } } }
  assert false, format("a {0}", a); } } }
test tc [main=Main]: {Main};
