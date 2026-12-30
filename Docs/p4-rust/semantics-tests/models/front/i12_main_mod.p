event e: int;
machine Main { start state S { entry { assert false, "Main"; } } }
machine Main2 { start state S { entry { assert false, "Main2"; } } }
test tc [main=Main]: (main Main2 in {Main, Main2});
