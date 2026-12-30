event e; 
machine Main { var n: int; start state S { entry { goto T; } exit { foo(); } } state T { entry { assert false, "T"; } }
 fun foo() { bar(); } fun bar() { goto S; } }
test tc [main=Main]: {Main};
