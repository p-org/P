//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: axiom total: not checked: it uses `before_of`, which neither the test nor its driver defines
//@ expect-property: axiom all_numbers: not checked: `i` can have too many values
//@ expect-property: axiom fine: held, evaluated
// Most axioms describe functions without a body. Those that cannot be evaluated are listed, and
// the check can still pass.
machine Main { start state S {} }
pure before_of(a: int, b: int): bool;
axiom total: forall (a: Main, b: Main) :: before_of(1, 2) || a == b;
axiom all_numbers: forall (i: int) :: i + 1 > i;
axiom fine: forall (i: int) :: 0 <= i && i < 9 ==> i * i < 81;
test tc {
  system { Main };
  main Main;
}
