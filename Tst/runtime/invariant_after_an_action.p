//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ schedules: 200
//@ expect-message: Invariant 'low' is false for n = Node(1), n.x = 3
//@ verify-replay: true
//@ verify-shrink: true
machine Node { var x: int; start state S { action up when x < 5 { x = x + 1; } } }
machine Main { start state S { entry { new Node(); } } }
invariant low: forall (n: Node) :: n.x < 3;
test tc { system { Main, Node }; main Main; }
