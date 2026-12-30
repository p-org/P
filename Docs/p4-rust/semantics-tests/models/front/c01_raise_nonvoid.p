event e;
machine Main { var x: int; start state S { entry { x = f(); assert false, "continued"; } on e do { assert false, "handled e"; } }
 fun f(): int { raise e; } }
test tc [main=Main]: {Main};
