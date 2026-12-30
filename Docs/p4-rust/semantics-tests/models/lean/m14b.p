event e: int;
machine Main { var t: int; start state S { entry { var z: int; z = 100; h(3); assert t == 103, format("{0}", t); } }
 fun h(k: int) { var z: int; z = k; t = 100 + z; } }
test tc [main=Main]: {Main};
