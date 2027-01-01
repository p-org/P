//@ verify: fail
//@ check: skip
// Two calls of a foreign function can return different values.
event e;
fun Rand(): int;
machine Main {
    start state S {
        entry {
            var a: int;
            var b: int;
            a = Rand();
            b = Rand();
            assert a == b;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
