event e; event f; event g;
machine Main { var n: int; start state S { entry foo; exit foo; on e do foo; on f goto T with foo; } state T { entry { foo(); assert false, format("{0}", n); } }
 fun foo() { n = n + 1; if (n == 1) { send this, e; send this, f; } } }
test tc [main=Main]: {Main};
