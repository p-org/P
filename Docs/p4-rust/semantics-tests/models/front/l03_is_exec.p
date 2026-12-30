event e;
machine C { start state S { } state T { } }
machine Main { start state S { entry { var c: machine; c = new C(); if (c is C) { assert false, "is C"; } if (this is T) { assert false, "T"; } assert false, "neither"; } } }
test tc [main=Main]: {Main, C};
