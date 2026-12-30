event eGo: int;
machine Client { start state S { entry (m: Main) { send m, eGo, 0; } } }
machine Main { var a: int;
  start state S { on eGo do (x: int) { a = 10 / x; } }
}
machine D { start state S { entry { var m: Main; var c: Client; m = new Main(); c = new Client(m); } } }
test tc [main=D]: { Main, Client, D };
