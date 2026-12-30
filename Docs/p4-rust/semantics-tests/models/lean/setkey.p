event eGo;
machine Main {
  var a: set[int]; var b: set[int]; var ss: set[set[int]]; var m: map[set[int], int];
  start state S { entry { a += (1); a += (2); b += (2); b += (1); ss += (a); assert !(b in ss); m[a] = 1; assert !(b in m); } on eGo do { } }
}
test tc [main=Main]: { Main };
