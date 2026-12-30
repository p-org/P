event e;
machine C { start state S { } state T { } }
machine Main { start state S { entry { var c: C; c = new C(); assert !(c is Bogus), "bogus"; assert c is S, "not S"; assert false, "end"; } } }
test tc [main=Main]: {Main, C};
