machine Main { var z: int; start state S { entry { var z: int; z = 1; bump(); assert z == 1, format("local {0}", z); check(); } }
 fun bump() { z = z + 10; } fun check() { assert z == 1, format("field {0}", z); } }
test tc [main=Main]: {Main};
