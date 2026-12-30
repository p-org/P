event eGo;
machine Main { var a: int;
  start state S { entry { assert forall (m: Main) :: m.a == 0; } on eGo do { } }
}
test tc [main=Main]: { Main };
