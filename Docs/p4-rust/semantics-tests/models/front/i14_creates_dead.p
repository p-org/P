machine C { start state S { } }
machine Main { start state S { entry { if (false) { new C(); } } } fun unused() { new C(); } }
test tc [main=Main]: {Main};
