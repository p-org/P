//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InitConditionViolation), perSender=bug(InitConditionViolation), bag=bug(InitConditionViolation)
//@ expect-message: Init-condition 1 is false for m = Main(0), m.limit = 3
// Every way through the setup is tried. The setup goes on after a choice, and through `goto`.
machine N { start state S {} }
machine Main {
  var limit: int;
  start state S {
    entry { limit = choose(3); new N(); goto T; }
  }
  state T { entry { limit = limit + choose(1); limit = limit - 1; } }
}
init forall (m: Main) :: m.limit < 3;
test tc {
  system { Main, N };
  main Main;
}
