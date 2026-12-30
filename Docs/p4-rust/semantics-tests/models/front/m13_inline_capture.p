event e: int;
machine Main { var t: int; var z: int; start state S { entry { h(3); } }
 fun h(k: int) { var z: int; z = k; receive { case e: (v: int) { t = v + z; } } } }
test tc [main=Main]: {Main};
