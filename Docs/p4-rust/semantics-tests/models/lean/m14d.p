event e: int;
machine Main { var t: int;
 start state S { entry { var z: int; z = 100; send this, e, 5; h(3); assert z == 7, format("{0}", z); } on e do (x: int) { } }
 fun h(k: int) { var z: int; receive { case e: (v: int) { z = 7; t = z; } } } }
test tc [main=Main]: {Main};
