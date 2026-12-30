event e: int;
machine Main { var t: int; var u: int;
 start state S { entry { var z: int; z = 100; send this, e, 5; h(3); assert t - u == 100, format("{0}", t); } on e do (x: int) { } }
 fun h(k: int) { var z: int; z = k; receive { case e: (v: int) { t = v + z; u = v; } } } }
test tc [main=Main]: {Main};
