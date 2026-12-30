machine C { start state S { } }
fun mk() creates C;
machine Main { start state S { entry { mk(); } } }
test tc [main=Main]: {Main};
