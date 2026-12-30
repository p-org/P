event e; event f;
machine Main { var n: int; start state S { entry { n = choose(1); send this, e; receive { case e: { send this, f; } } receive { case f: { assert n == 1, "n seen"; } } } } }
test tc [main=Main]: { Main };
