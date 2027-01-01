//@ mode: check
//@ flags: --invariants
//@ schedules: 300
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: reachable middle_first: reached
//@ expect-property: reachable backwards: reached
//@ expect-property: invariant in_the_order_of_the_sequence: held
// A `send all` over a set tries every order, and one over a sequence only its own.
event eAsk;
event eTell;
machine Node(id: int) { ignore eAsk, eTell; }
machine Main {
  entry {
    var nodes = [new Node(0), new Node(1), new Node(2)];
    send all {nodes[0], nodes[1], nodes[2]}, eAsk;
    send all nodes, eTell;
  }
}
pure asked_before(first: int, second: int): bool = exists (a: eAsk, b: eAsk, n: Node, m: Node) ::
  a targets n && b targets m && a before b && n.id == first && m.id == second;
reachable middle_first: asked_before(1, 0) && asked_before(0, 2);
reachable backwards: asked_before(2, 1) && asked_before(1, 0);
invariant in_the_order_of_the_sequence: forall (a: eTell, b: eTell, n: Node, m: Node) ::
  a targets n && b targets m && a before b ==> n.id < m.id;
test tc { system { Main, Node }; main Main; }
