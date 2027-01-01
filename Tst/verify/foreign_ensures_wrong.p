//@ verify: fail
//@ check: skip
// 'ensures' says nothing more than it states.
event e;
fun Rand(low: int, high: int) return (r: int);
    requires low <= high;
    ensures low <= r && r <= high;
machine Main {
    start state S {
        entry {
            var a: int;
            a = Rand(1, 5);
            assert a < 5;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
