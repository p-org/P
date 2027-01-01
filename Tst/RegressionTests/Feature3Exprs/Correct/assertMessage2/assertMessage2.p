machine Main {
  start state Init {
    entry {
      var m: map[int, int];
      assert !(1 in m), f"Yay! {m[1]}";
    }
  }
}

fun foo() : int {
  if($)
    return 0;

  assert false, "A";
}
