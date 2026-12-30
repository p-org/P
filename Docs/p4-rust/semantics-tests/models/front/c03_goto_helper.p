machine Main { var x: int; start state S { entry { f(); assert false, "continued"; } } state T { entry { assert false, "in T"; } }
 fun f() { goto T; } }
test tc [main=Main]: {Main};
