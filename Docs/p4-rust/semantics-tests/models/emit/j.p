event eA; spec Q observes eA { start state S { on eA do { assume false; } } }
machine Main { start state S { entry { announce eA; assert false, "after a false assume in a spec"; } } }
test tc [main=Main]: assert Q in { Main };
