enum E { foo = 3, bar = 5 }
event foo;
machine Main { start state S { entry { send this, foo; } on foo do { assert false, "event"; } } }
test tc [main=Main]: {Main};
