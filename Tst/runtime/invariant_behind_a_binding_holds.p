//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: init-condition 1: held
//@ expect-property: invariant slow_ones: held
//@ expect-property: invariant fast_ones: held
//@ expect-property: invariant all: held
// `new Slow()` creates a machine with the code of `Fast` here. A property asks which code runs, so
// `forall (f: Fast)` covers that machine and `forall (s: Slow)` does not.
event eGo;
machine Slow { var speed: int; start state S { entry { speed = 1; } ignore eGo; } }
machine Fast { var speed: int; start state S { entry { speed = 9; } ignore eGo; } }
machine Main { start state S { entry { send (new Slow()), eGo; } } }
init exists (f: Fast) :: f.speed == 0;
invariant slow_ones: forall (s: Slow) :: s.speed == 5;
invariant fast_ones: exists (f: Fast) :: f.speed == 0 || f.speed == 9;
invariant all: forall (m: machine) :: m is Main || m is Fast;
test tc {
  system replace Slow with Fast in { Main, Slow };
  main Main;
}
