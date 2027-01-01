//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InitConditionViolation), perSender=bug(InitConditionViolation), bag=bug(InitConditionViolation)
//@ expect-message: Init-condition 1 is false for m = Main(0), m.x = 1
// `receive` ends the setup too.
event eGo;
machine N(m: Main) { start state S { entry { send m, eGo; } } }
machine Main {
  var x: int;
  start state S { entry { new N(this); x = 1; receive { case eGo {} } x = 2; } }
}
init forall (m: Main) :: m.x == 2;
test tc {
  system { Main, N };
  main Main;
}
