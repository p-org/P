event e;
machine Main { start state S { defer e; entry { raise e; } } }
test tc [main=Main]: { Main };
