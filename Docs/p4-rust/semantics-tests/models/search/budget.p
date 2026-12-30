machine Main { start state S { entry { var i: int; while (i < 300000) { i = i + 1; } } } }
test tc [main=Main]: { Main };
