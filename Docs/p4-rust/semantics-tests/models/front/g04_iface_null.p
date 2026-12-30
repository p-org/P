interface I(int) receives;
machine A { start state S { entry (x: int) { } } }
machine Main { var i: A; start state S { entry { assert false, format("{0}", i == null); } } }
test tc [main=Main]: {Main, A};
