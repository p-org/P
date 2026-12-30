event e1; event e2;
machine Srv receives e1; { start state S { ignore e1, e2; } }
machine Main { start state S { entry { var s: machine; s = new Srv() as machine; send s, e2; } } }
test tc [main=Main]: {Main, Srv};
