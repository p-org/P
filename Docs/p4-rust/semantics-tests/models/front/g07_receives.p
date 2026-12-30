event e1; event e2;
machine C receives e1; { start state S { ignore e1, e2; } }
machine Main { start state S { entry { var c: machine; c = new C(); send c, e2; } } }
test tc [main=Main]: {Main, C};
