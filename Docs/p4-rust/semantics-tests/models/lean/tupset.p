event eGo;
machine Main {
  var a: (s: set[int], n: int); var b: (s: set[int], n: int); var x: set[int]; var y: set[int];
  start state S { entry { x = default(set[int]); y = default(set[int]); x += (1); x += (2); y += (2); y += (1);
    a = (s = x, n = 0); b = (s = y, n = 0); assert a != b; } on eGo do { } }
}
test tc [main=Main]: { Main };
