event e1; event e2;
machine C { start state S { ignore e1, e2; } }
machine Main sends; { start state S { entry { var c: C; c = new C(); send c, e2; } } }
test tc [main=Main]: {Main, C};
