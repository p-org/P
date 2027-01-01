//@ verify: pass
//@ check: pass
// Updates of sets and maps inside other values.
event e;
type tRec = (s: set[int], m: map[int, int]);
machine Main {
    start state S {
        entry {
            var r: tRec;
            var a: map[int, map[int, set[int]]];
            r.s.add(1);
            r.m.insertNew(2, 6);
            r.m[3] = 7;
            assert 1 in r.s && r.m[2] == 6 && r.m[3] == 7;
            r.s.remove(1);
            r.m.remove(2);
            assert !(1 in r.s) && !(2 in r.m) && 3 in r.m;
            a[0] = default(map[int, set[int]]);
            a[0][1] = r.s;
            a[0][1].add(4);
            assert 4 in a[0][1];
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
