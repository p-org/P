//@ verify: pass
//@ check: skip
// 'requires' is checked at the call.
event e;
fun Rand(k: int) return (r: int);
    requires k > 0;
machine Main {
    start state S {
        entry {
            var a: int;
            a = Rand(1);
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
