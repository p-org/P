event eGo;
enum E1 { X = 3, Y = 1 }
machine Main { var a: E1; var m: map[int, seq[int]]; var i: int;
  start state S { entry { i = 0; m[1] = default(seq[int]); m[1][i] = 4; } on eGo do { } }
}
test tc [main=Main]: { Main };
