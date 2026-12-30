machine Main { var x: int; start state S { entry { var x: int; x = 5; g(); } } fun g() { assert false, format("field {0}", x); } }
test tc [main=Main]: {Main};
