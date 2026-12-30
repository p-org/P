event eGo: int;
machine Main {
  start state S { entry { var m: machine; m = new Server(); send m, eGo, 1; } }
}
machine Server { start state S { on eGo do (x: int) { } } }
machine BadServer { start state S { on eGo do (x: int) { assert false; } } }
test tcBad [main=Main]: { Main, BadServer -> Server };
