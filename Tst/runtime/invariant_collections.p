//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant methods: held
//@ expect-property: invariant literals: held
//@ expect-property: invariant in_literals: held
//@ expect-property: invariant in_collections: held
//@ expect-property: invariant with_calls: held
// Methods and literals in invariants mean the same as in handlers.
event eGo;
enum Color { Red, Green }
machine Main {
  var xs: seq[int] = [3, 1, 2];
  var ages: map[string, int] = {"a": 1, "b": 2};
  var seen: set[int] = {1, 3};
  var copies: seq[int];
  var keys_: set[string];
  start state S {
    entry {
      for (x in xs) { copies.append(x); }
      keys_ = ages.keys();
      send this, eGo;
    }
    on eGo do { xs.append(copies.last()); seen.add(9); }
  }
}
pure one(b: bool): bool = b;
pure next(n: int): int = n + 1;
invariant methods: forall (m: Main) ::
  (!m.copies.isEmpty() ==> m.copies.last() == 2 && m.copies.first() == m.xs.first()
    && m.ages.keys() == m.keys_ && m.copies.size() + 1 >= m.xs.size())
  && m.ages.get("c", 7) == 7 && m.ages.get("b", 7) == 2
  && m.ages.contains("a") && !m.ages.keys().contains("c") && m.ages.values() == [1, 2]
  && m.seen.contains(3) && m.xs.contains(1);
invariant literals: forall (m: Main) ::
  (m.copies == [] || m.copies == [3, 1, 2]) && m.ages == {"b": 2, "a": 1} && m.seen != {}
  && [1, 2].size() == 2 && {2, 1, 2} == {1, 2} && {Red, Green}.size() == 2 && {1: 5, 2: 6}[2] == 6;
invariant in_literals: forall (x: int, y: int) :: x in [4, 5, 5] && y in {1: true, 2: false} ==> x > y;
invariant in_collections: forall (m: Main, x: int, k: string) ::
  m.copies.contains(x) && k in m.ages.keys() ==> x <= 3 && k <= "b";
invariant with_calls: exists (x: int) :: [next(1), next(2)].contains(x) && x == [next(1), next(2)].last();
test tc { system { Main }; main Main; }
