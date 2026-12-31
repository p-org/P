//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'other_side' cannot be evaluated for p = Main(0), p.turn = true, p.m = {1: 1}, p.m[1] = 1: `p.m` has no key 2
// Only one of the two values is evaluated. `one_side` never reads the entry that is missing.
event eGo;
machine Main {
  var m: map[int, int]; var turn: bool;
  start state S { entry { m[1] = 1; send this, eGo; } on eGo do { turn = true; } }
}
invariant one_side: forall (p: Main) :: (if (2 in p.m) p.m[2] else p.m[1]) == 1;
invariant other_side: forall (p: Main) :: (if (p.turn) p.m[2] else p.m[1]) == 1;
test tc { system { Main }; main Main; }
