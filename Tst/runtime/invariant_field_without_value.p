//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant peers_differ: held
//@ expect-property: of them without a machine that has a field without a value
//@ expect-property: invariant told: held
// `peer` has no value until `ePeer` arrives. Until then `peers_differ` leaves the machine out.
// `told` asks whether there is a value, so it looks at every machine.
event ePeer: N;
machine N {
  var peer: N;
  var knows: bool;
  start state S { on ePeer do (n: N) { peer = n; knows = true; } }
}
machine Main {
  start state S {
    entry {
      var a: N; var b: N;
      a = new N(); b = new N();
      send a, ePeer, b; send b, ePeer, a;
    }
  }
}
invariant peers_differ: forall (a: N, b: N) :: a != b ==> a.peer != b.peer && a.peer.peer != b;
invariant told: forall (a: N) :: a.knows == (a.peer != default(N));
test tc {
  system { Main, N };
  main Main;
}
