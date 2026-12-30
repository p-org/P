event e1: int; event e2;
machine A receives e1, e2; { start state S { on e1 do (x: int) { assert false, "A"; } } }
machine B receives e1; { start state S { on e1 do (x: int) { assert false, "B"; } } }
machine Main { var a: A; var m: machine; start state S { entry { m = new B(); a = m to A; send a, e1, 1; } } }
test tc [main=Main]: {Main, A, B};
