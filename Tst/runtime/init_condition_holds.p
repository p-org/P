//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: init-condition 1: held, evaluated
//@ expect-property: init-condition 2: held, evaluated
//@ expect-property: init-condition 3: held, evaluated
//@ expect-property: init-condition 4: held, evaluated
// The conditions hold at the end of the setup, before the first `send`. They are false before
// that, or later: N has not run its entry code yet, and its message is still to come.
event eAdd;
machine N {
  var x: int;
  var sum: int;
  start state S { entry { x = 5; } on eAdd do { sum = sum + 1; } }
}
machine Main {
  var nodes: set[N];
  var ready: bool;
  start state S {
    entry {
      nodes += (new N());
      nodes += (new N());
      ready = true;
      send nodes[0], eAdd;
      ready = false;
    }
  }
}
init-condition forall (m: Main) :: m.ready && sizeof(m.nodes) == 2;
init-condition forall (n: N) :: n.x == 0 && n.sum == 0;
init-condition forall (n: N) :: n is S && (forall (m: Main) :: n in m.nodes);
init-condition !(exists (e: eAdd) :: sent e);
test tc [main=Main]: { Main, N };
