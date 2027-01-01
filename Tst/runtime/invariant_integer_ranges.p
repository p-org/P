//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant between: held
//@ expect-property: invariant of_a_set: held
//@ expect-property: invariant of_keys: held
//@ expect-property: invariant of_values: held
//@ expect-property: invariant equal: held
//@ expect-property: invariant either: held
//@ expect-property: invariant nested: held
//@ expect-property: invariant found: held
//@ expect-property: invariant booleans: held
//@ expect-property: invariant enums: held
//@ expect-property: invariant names: held
// Every way to limit the values of a variable.
enum Color { RED = 3, BLUE = 7 }
event eGo;
machine Main {
  var xs: seq[int]; var ss: set[int]; var m: map[int, string]; var hi: int; var c: Color;
  start state S {
    entry {
      xs.insert(0, 4); xs.insert(1, 9); ss.add(4); ss.add(9); m[1] = "a"; m[2] = "b"; hi = 1; c = BLUE;
      send this, eGo;
    }
    on eGo do { xs.insert(2, 12); ss.add(12); m[3] = "c"; hi = 2; c = RED; }
  }
}
invariant between: forall (p: Main, i: int) :: 0 <= i && i <= p.hi ==> p.xs[i] in p.ss;
invariant of_a_set: forall (p: Main, x: int) :: x in p.ss ==> exists (i: int) :: i >= 0 && i < p.xs.size() && p.xs[i] == x;
invariant of_keys: forall (p: Main, k: int) :: k in p.m ==> k <= p.hi + 1;
invariant of_values: forall (p: Main, s: string) :: s in p.m.values() ==> exists (k: int) :: k in p.m && p.m[k] == s;
invariant equal: forall (p: Main, x: int) :: x == p.hi + 1 ==> x in p.m;
invariant either: forall (p: Main, x: int) :: x in p.ss || x == 9 ==> x >= 4;
invariant nested: forall (p: Main, x: int) :: x in p.ss ==> forall (y: int) :: y > x && y < x + 3 ==> !(y in p.ss);
invariant found: exists (x: int) :: x > 3 && x < 5;
invariant booleans: forall (b: bool) :: b || !b;
invariant enums: forall (p: Main) :: exists (k: Color) :: p.c == k;
invariant names: forall (p: Main, s: string) :: s == "zz" ==> !(s in p.m.values());
test tc {
  system { Main };
  main Main;
}
