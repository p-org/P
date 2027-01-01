//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ schedules: 300
//@ expect-message: Invariant 'in_order' is false
//@ verify-replay: true
// A declared bag gives the second of two equal messages first, whatever the default buffer is.
event eGo: int;
machine N [buffer = bag] { start state S { ignore eGo; } }
machine Main { start state S { entry { var n: N = new N(); send n, eGo, 1; send n, eGo, 1; } } }
invariant in_order: forall (a: eGo, b: eGo) :: a before b && received b ==> received a;
test tc { system { Main, N }; main Main; }
