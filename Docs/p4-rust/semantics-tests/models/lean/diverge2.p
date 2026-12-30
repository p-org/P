event eGo;
machine Main {
  start state S { entry { while (true) { send this, eGo; } } on eGo do { assert false; } }
}
test tc [main=Main]: { Main };
