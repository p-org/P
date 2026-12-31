//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'other_event' is false for m = Main(0), m.next = eGo
// Nothing assigns `next`, but its declaration gives it a value. So this machine counts.
event eGo;
machine Main { var next: event = eGo; start state S { } }
invariant other_event: forall (m: Main) :: m.next != eGo;
test tc { system { Main }; main Main; }
