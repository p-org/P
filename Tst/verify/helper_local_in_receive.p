//@ verify: unsupported
//@ check: fail
// A helper's local inside 'receive' is not the caller's local of the same name.
event e: int;
machine Main {
    start state S {
        entry {
            var z: int;
            z = 100;
            send this, e, 5;
            h(3);
            assert z == 7;
        }
        ignore e;
    }
    fun h(k: int) {
        var z: int;
        receive { case e (v: int) { z = 7; } }
    }
}
test tc {
  system { Main };
  main Main;
}
