//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'balance' is false for m = Main(1), m.total = 3, Sum.n = 
//@ expect-property: invariant knows: held
// An invariant may read the fields and the state of a spec.
event eIn: int; event eOut: int;
machine Main {
  var total: int;
  start state S {
    entry { total = 3; send this, eIn, 1; send this, eIn, 2; send this, eOut, 2; }
    ignore eIn, eOut;
  }
}
spec Sum observes eIn, eOut {
  var n: int;
  start state Empty {
    on eIn do (x: int) { n = n + x; goto Some; }
    ignore eOut;
  }
  state Some {
    on eIn do (x: int) { n = n + x; }
    on eOut do (x: int) { n = n - x; }
  }
}
invariant knows: (Sum is Some) == (exists (e: eIn) :: sent e);
invariant balance: forall (m: Main) :: m.total == Sum.n;
test tc {
  system { Main };
  main Main;
  check Sum;
}
