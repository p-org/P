event eGo;
machine Main {
  var a: set[int]; var b: set[int]; var ss: set[set[int]]; 
  start state S { entry { a = default(set[int]); b = default(set[int]); ss = default(set[set[int]]); a += (1); a += (2); b += (2); b += (1); ss += (a); assert !(b in ss);  } on eGo do { } }
}
test tc [main=Main]: { Main };
