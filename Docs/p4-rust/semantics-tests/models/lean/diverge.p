event eGo;
machine Bad { start state S { on eGo do { assert false; } } }
machine Main {
  var a: int; 
  start state S { entry { var b: machine; b = new Bad(); while (true) { send b, eGo; } } }
}
test tc [main=Main]: { Main, Bad };
