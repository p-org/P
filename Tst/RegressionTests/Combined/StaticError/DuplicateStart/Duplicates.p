machine m2(x: bool) {	
	start state S1 {
    entry { Foo(x); }
	}

  start state S2 {
    entry Foo;
  }

  fun Foo(x: bool) {
  }
}
