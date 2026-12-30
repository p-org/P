event e; event f; event g: int;
machine Main { var n: int; var k: int; start state S { entry { n = choose(2); send this, e; } on e do { send this, f; } on f do { W(); } } fun W() { send this, e; receive { case e: { k = n; if (k == 0) assert false, "n seen"; } } } }
test tc [main=Main]: { Main };
