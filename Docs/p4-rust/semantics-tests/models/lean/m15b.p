event e;
machine Main { var z: int; start state S { entry { var z: int; z = 1; bump(); assert z == 11, format("local {0}", z); } ignore e; }
 fun bump() { z = z + 10; } }
test tc [main=Main]: {Main};
