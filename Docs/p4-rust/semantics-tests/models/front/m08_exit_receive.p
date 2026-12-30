event e; 
machine Main { var n: int; start state S { entry { send this, e; goto T; } exit { foo(); } } state T { entry { assert false, "T"; } }
 fun foo() { receive { case e: { n = 1; } } } }
test tc [main=Main]: {Main};
