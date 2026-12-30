event e; event e2; event idle; event got;
machine I { start state S { entry (x: machine) { xx = x; } on null do { if (!done) { send xx, idle; done = true; } } on e do { send xx, got; raise halt; } } var xx: machine; var done: bool; }
machine X { start state S { on e2 goto A; ignore idle, got; } state A { on idle goto B; on got goto Z; } state B { on got do { assert false, "e2 idle got"; } } state Z { ignore idle, got; } }
machine A { start state S { entry (p: (machine, machine)) { send p.0, e; send p.1, e2; } } }
machine U15 { start state S { entry { var x: machine; var i: machine; x = new X(); i = new I(x); new A((i, x)); } } }
test tU15z [main=U15]: { U15, I, X, A };
