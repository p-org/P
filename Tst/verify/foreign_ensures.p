//@ verify: pass
//@ check: skip
// The result of every call satisfies 'ensures'.
event e;
fun Rand(low: int, high: int) return (r: int);
    requires low <= high;
    ensures low <= r && r <= high;
machine Main {
    start state S {
        entry {
            var a: int;
            var b: int;
            a = Rand(1, 5);
            b = Rand(a, 9);
            assert a >= 1 && b >= a && b <= 9;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
