event e: int;
machine Main { var x: int; start state S { entry { send this, e, 5; } on e do (x: int) { set7(); assert x == 7, format("{0}", x); } }
 fun set7() { x = 7; } }
test tc [main=Main]: {Main};
