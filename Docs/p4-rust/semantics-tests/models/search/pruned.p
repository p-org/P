machine Main { start state S { entry { assume false; assert false, "never"; } } }
test tc [main=Main]: { Main };
