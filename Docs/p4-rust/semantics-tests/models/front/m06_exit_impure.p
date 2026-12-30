event e; 
machine Main { var n: int; start state S { entry { goto T; } exit { foo(); } } state T { entry { assert false, "T"; } }
 fun foo() { raise e; } }
test tc [main=Main]: {Main};
