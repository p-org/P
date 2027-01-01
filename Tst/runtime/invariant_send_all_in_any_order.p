//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'in_the_order_of_the_set' is false for
//@ verify-replay: true
// Nobody but the invariant can tell in which order the messages were sent: no spec sees them, and
// the nodes ignore them.
event eAsk;
machine Node(id: int) { ignore eAsk; }
machine Main { entry { send all {new Node(0), new Node(1), new Node(2)}, eAsk; } }
invariant in_the_order_of_the_set: forall (a: eAsk, b: eAsk, n: Node, m: Node) ::
  a targets n && b targets m && a before b ==> n.id < m.id;
test tc { system { Main, Node }; main Main; }
