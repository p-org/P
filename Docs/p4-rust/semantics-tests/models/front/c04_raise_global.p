event e: int;
fun f() { raise e, 3; }
machine Main { var x: int; start state S { entry { f(); assert false, "continued"; } on e do (y: int) { assert false, format("got {0}", y); } } }
test tc [main=Main]: {Main};
