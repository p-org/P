//@ verify: pass
//@ check: skip
// A call returns one value.
event e;
fun Rand(k: int): int;
machine Main {
    start state S {
        entry {
            var a: int;
            a = Rand(3);
            if (a > 0) { assert a != 0; }
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
