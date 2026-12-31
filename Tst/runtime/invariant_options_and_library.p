//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant options: held
//@ expect-property: invariant reads: held
//@ expect-property: invariant sequences: held
//@ expect-property: invariant sets: held
//@ expect-property: invariant numbers: held
//@ expect-property: invariant messages: held
//@ expect-property: invariant names: held
//@ expect-property: reachable full: reached
//@ expect-property: reachable empty: reached

// Options and the operations of the library mean the same in an invariant as in a handler.

event eAdd: (id: int, from: option[machine]);

pure place(s: seq[int], n: int): int = s.indexOf(n).getOr(-1);

machine Main {
    var last: option[int];
    var log: seq[int];
    var ids: set[int];
    var old: set[int];
    var ages: map[int, int];
    var name: string;

    entry {
        send this, eAdd, (id = 2, from = none);
        send this, eAdd, (id = 5, from = this);
    }
    on eAdd do (r) {
        last = r.id;
        log = log + [r.id];
        old = ids;
        ids = ids.union({r.id});
        ages[r.id] = r.id * 10;
        name = f"{r.id}";
    }
}

invariant options: forall (m: Main) :: m.last == none == (m.log == []) && (m.last != none ==> m.last == m.log[m.log.size() - 1]) && m.last != 3;
invariant reads: forall (m: Main, n: int) :: n in {0, 2, 5} ==> m.ages.get(n) == (if (n in m.ids) n * 10 else none) && m.ages.get(n).getOr(n * 10) == n * 10;
invariant sequences: forall (m: Main) :: m.log + [] == m.log && m.log.slice(0, m.log.size()) == m.log && (forall (n: int) :: n in m.log ==> m.log.slice(place(m.log, n), place(m.log, n) + 1) == [n]) && place(m.log, 9) == -1;
invariant sets: forall (m: Main) :: m.old.isSubsetOf(m.ids) && m.old.intersect(m.ids) == m.old && m.old.difference(m.ids) == {} && m.ids.difference(m.old).size() <= 1 && forall (n: int) :: n in m.ids.union({1}) ==> n == 1 || n in m.log;
invariant numbers: forall (m: Main) :: m.log.sum() == m.ids.sum() && abs(-m.log.sum()) == m.log.sum() && min(m.log.sum(), 3, 8) == (if (m.log.size() == 0) 0 else if (m.log.sum() == 2) 2 else 3) && max(1.5, 0.5) == 1.5;
invariant messages: forall (e: eAdd) :: e.from == none == (e.id == 2) && (e.from != none ==> exists (m: Main) :: e.from == m);
invariant names: forall (m: Main) :: m.name + "" == m.name && (m.last == 5 ==> "id " + m.name == "id 5");
reachable full: exists (m: Main) :: m.last.getOr(0) == 5 && m.log.indexOf(5) == 1;
reachable empty: exists (m: Main) :: m.last == none;

test tc {
    system { Main };
    main Main;
}
