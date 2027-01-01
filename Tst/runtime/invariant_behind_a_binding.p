//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'slow' is false for f = Fast(1), f.speed = 9
event eGo;
machine Slow { var speed: int; start state S { entry { speed = 1; } ignore eGo; } }
machine Fast { var speed: int; start state S { entry { speed = 9; } ignore eGo; } }
machine Main { start state S { entry { send (new Slow()), eGo; } } }
invariant slow: forall (f: Fast) :: f.speed < 5;
test tc {
  system replace Slow with Fast in { Main, Slow };
  main Main;
}
