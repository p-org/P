event e: int;
machine Main { var t: int; start state S { entry { var z: int; z = 100; send this, e, 5; h(3); assert t == 105, format("{0}", t); } }
 fun h(k: int) { var z: int; z = k; receive { case e: (v: int) { t = v + z; } } } }
test tc [main=Main]: {Main};
