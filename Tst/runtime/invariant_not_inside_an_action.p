//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ schedules: 200
//@ expect-property: invariant even: held
//@ expect-property: invariant paired: held
// An action can pause at a `send`, as here before the second one. Its machine is then in the middle
// of a segment, so nothing has to hold.
event eOne: int;
event eTwo: int;
spec Order observes eOne, eTwo { start state S { ignore eOne, eTwo; } }
machine Node(peer: Sink) {
  var x: int;
  var left: int = 2;
  start state S {
    action work when left > 0 {
      left = left - 1;
      x = x + 1;
      send peer, eOne, left;
      send peer, eTwo, left;
      x = x + 1;
    }
  }
}
machine Sink { start state S { ignore eOne, eTwo; } }
machine Main { start state S { entry { var s: Sink = new Sink(); new Node(s); new Node(s); } } }
invariant even: forall (n: Node) :: n.x % 2 == 0 && n.x == 4 - 2 * n.left;
invariant paired: forall (a: eOne) :: exists (b: eTwo) :: a.payload == b.payload;
test tc { system { Main, Node, Sink }; main Main; check Order; }
