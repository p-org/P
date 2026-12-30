event eGo;
fun Rand(): int;
machine Main {
  var a: int; var b: int;
  start state S { entry { a = Rand(); b = Rand(); assert a == b; } on eGo do { } }
}
test tc [main=Main]: { Main };
