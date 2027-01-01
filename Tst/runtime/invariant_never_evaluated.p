//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=discarded, perSender=discarded, bag=discarded
//@ expect-property: invariant started: not checked:
// Every run is discarded in the setup, so there is no state in which the invariant is evaluated.
machine N { start state S { } }
machine Main { start state S { entry { new N(); assume false; } } }
invariant started: forall (n: N) :: n is S;
test tc {
  system { Main, N };
  main Main;
}
