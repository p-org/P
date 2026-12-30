event eGo;
machine Main {
  var a: seq[set[int]]; var x: set[int]; var y: set[int];
  start state S { entry { x = default(set[int]); y = default(set[int]); x += (1); x += (2); y += (2); y += (1);
    a = default(seq[set[int]]); a += (0, x); assert !(y in a); } on eGo do { } }
}
test tc [main=Main]: { Main };
