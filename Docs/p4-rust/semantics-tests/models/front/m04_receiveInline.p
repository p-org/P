event e: int; event go;
machine Main { var t: int; start state S { entry { send this, e, 5; h(3); assert t == 8, format("{0}", t); } }
 fun h(k: int) { var z: int; z = k; receive { case e: (v: int) { t = v + z; z = 0; } } assert z == 0, "z"; } }
test tc [main=Main]: {Main};
