event e;
machine C { start state S { } }
fun f() { new C(); }
machine Main { start state S { entry { send this, e; } on e do { } } }
spec Sp observes e { start state S { on e do { f(); } } }
test tc [main=Main]: assert Sp in {Main, C};
