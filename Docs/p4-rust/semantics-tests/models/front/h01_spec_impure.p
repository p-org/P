event e;
fun f(): bool { return g(); }
fun g(): bool { return $; }
machine Main { start state S { entry { send this, e; } on e do { } } }
spec Sp observes e { start state S { on e do { if (h()) { assert false; } } } fun h(): bool { return f(); } }
test tc [main=Main]: assert Sp in {Main};
