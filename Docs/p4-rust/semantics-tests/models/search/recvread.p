event e; event f;
machine Main { var n: int; start state S { entry { n = choose(2); send this, e; receive { case e: { send this, f; } } receive { case f: { assert n == 0, "n seen"; } } } } }
test tc [main=Main]: { Main };
