event e; event after; event unused;
machine C { start state S { entry { receive { case e: { } } announce after; } } }
machine Main { start state S { entry { var c: machine; c = new C(); send c, halt; } } }
spec Mid observes after { start state S { on after do { assert false, "code after receive ran"; } } }
test tc [main=Main]: assert Mid in { Main, C };
