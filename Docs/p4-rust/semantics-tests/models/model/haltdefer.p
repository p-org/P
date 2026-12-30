event e; event done; event bad;
machine C { start state S { on halt do { announce bad; } entry { receive { case e: { } } } } }
machine Main { start state S { entry { var c: machine; c = new C(); send c, halt; } } }
spec Mid observes bad { start state S { on bad do { assert false, "own halt handler ran"; } } }
test tc [main=Main]: assert Mid in { Main, C };
