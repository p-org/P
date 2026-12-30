event x;
machine D { start state S { on x do { assert false, "real bug"; } } }
machine A { start state S { entry (d: machine) { send d, x; assume false; } } }
machine Main { start state S { entry { var d: machine; d = new D(); new A(d); } } }
test tc [main=Main]: { Main, A, D };
