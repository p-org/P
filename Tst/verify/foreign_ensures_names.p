//@ verify: pass
//@ check: skip
// The parameters can have the name of a machine's variable, or 's'.
event e;
fun Pick(s: set[int], limit: int) return (x: int);
    requires s.size() > 0;
    ensures x in s || x == limit;
machine Main {
    var limit: int;
    start state S {
        entry {
            var all: set[int];
            var x: int;
            all.add(3);
            x = Pick(all, 4);
            assert x == 3 || x == 4;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
