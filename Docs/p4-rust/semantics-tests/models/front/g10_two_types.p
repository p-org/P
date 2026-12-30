event e1: int;
machine A { start state S { on e1 do (x: int) { assert false, "A"; } } }
machine B { start state S { on e1 do (x: int) { assert false, "B"; } } }
machine Main { var a: A; start state S { entry { a = new B(); send a, e1, 1; } } }
test tc [main=Main]: {Main, A, B};
