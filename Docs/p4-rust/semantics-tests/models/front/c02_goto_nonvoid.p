machine Main { var x: int; start state S { entry { x = f(); assert false, "continued"; } } state T { entry { assert false, "in T"; } }
 fun f(): int { goto T; } }
test tc [main=Main]: {Main};
