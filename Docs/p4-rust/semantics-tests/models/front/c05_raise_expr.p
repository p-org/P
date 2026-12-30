event e: int;
machine Main { var x: int; start state S { entry { if (true || f()) { x = 1; } assert false, format("short {0}", x); } on e do (y: int) { assert false, format("got {0}", y); } }
 fun f(): bool { assert false, "evaluated"; return true; } }
test tc [main=Main]: {Main};
