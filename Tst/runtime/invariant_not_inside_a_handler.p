//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
// Each handler breaks the invariant and restores it. In between it sends, creates a machine and
// makes a choice, so other machines run while it is broken.
event eGo; event eNoise;
machine N {
  var a: int;
  var b: int;
  start state S {
    on eGo do {
      a = a + 1;
      send this, eNoise;
      if ($) { new Quiet(); }
      send this, eNoise;
      b = b + 1;
    }
    ignore eNoise;
  }
}
machine Quiet { start state S { } }
machine Main {
  start state S {
    entry { var n: N; var m: N; n = new N(); m = new N(); send n, eGo; send m, eGo; }
  }
}
invariant same: forall (n: N) :: n.a == n.b;
test tc {
  system { Main, N, Quiet };
  main Main;
}
