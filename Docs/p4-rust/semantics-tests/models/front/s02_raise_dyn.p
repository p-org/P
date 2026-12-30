event e: (a: int, b: int); event u;
machine Main { start state S { entry { var v: event; v = e; raise v, "bad"; } on e do { assert false, "ran"; } } }
test tc [main=Main]: {Main};
