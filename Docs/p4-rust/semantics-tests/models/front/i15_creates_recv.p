event e;
machine C { start state S { } }
machine Main { start state S { entry { receive { case e: { new C(); } } } } }
test tc [main=Main]: {Main};
