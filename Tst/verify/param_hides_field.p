//@ verify: fail
//@ check: fail
// The helper writes the field, not the parameter of the same name.
event e: int;
machine Main {
    var x: int;
    start state S {
        entry { send this, e, 5; }
        on e do (x: int) {
            set7();
            assert x == 7;
        }
    }
    fun set7() { x = 7; }
}
test tc {
  system { Main };
  main Main;
}
