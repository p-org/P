//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: the calls of pure function `up` are nested too deep; does its recursion end?
// A pure function that never ends is an error of the invariant that calls it. The quantifiers make
// each call use much stack.
machine Main { var x: int; start state S { entry { x = 1; } } }
pure up(m: Main, n: int): bool =
  forall (a: Main) :: a == m ==>
    forall (b: Main, i: int) :: b == a && i == n ==> exists (c: set[Main]) :: b in c && !(!up(b, i + 1));
invariant ends: forall (m: Main) :: up(m, m.x);
test tc {
  system { Main };
  main Main;
}
