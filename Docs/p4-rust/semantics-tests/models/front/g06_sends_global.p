event e1; event e2;
fun snd(c: machine) { send c, e2; }
machine C { start state S { ignore e1, e2; } }
machine Main sends e1; { start state S { entry { var c: machine; c = new C(); snd(c); } } }
test tc [main=Main]: {Main, C};
