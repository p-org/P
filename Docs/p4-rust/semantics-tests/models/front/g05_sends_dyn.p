event e1; event e2;
machine C { start state S { ignore e1, e2; } }
machine Main sends e1; { start state S { entry { var c: machine; var v: event; c = new C(); v = e2; send c, v; } } }
test tc [main=Main]: {Main, C};
