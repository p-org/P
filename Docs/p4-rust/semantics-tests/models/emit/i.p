event eAdd: string; event eEnd;
spec First observes eAdd, eEnd { var s: set[string]; start state S { on eAdd do (x: string) { s += (x); } on eEnd do { assert s[0] == "b", format("first is {0}", s[0]); } } }
machine Main { start state S { entry { announce eAdd, "b"; announce eAdd, "a"; announce eEnd; } } }
test tc [main=Main]: assert First in { Main };
