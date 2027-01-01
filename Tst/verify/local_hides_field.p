//@ verify: fail
//@ check: fail
// The helper writes the field, not the local of the same name.
event e;
machine Main {
    var z: int;
    start state S {
        entry {
            var z: int;
            z = 1;
            bump();
            assert z == 11;
        }
        ignore e;
    }
    fun bump() { z = z + 10; }
}
test tc {
  system { Main };
  main Main;
}
