//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InitConditionViolation), perSender=bug(InitConditionViolation), bag=bug(InitConditionViolation)
//@ expect-message: Init-condition 2 is false for m = Main(0), m.count = 2. This test sets up a system that `p verify` does not cover, because the proof assumes this fact
//@ expect-property: init-condition 1: held, evaluated
//@ expect-property: init-condition 2: VIOLATED, evaluated
// The test creates two machines, but the proof is about systems with one. No invariant is false,
// because the run ends at the end of the setup.
event eGo;
machine N { start state S { ignore eGo; } }
machine Main {
  var count: int;
  start state S {
    entry {
      var n: N;
      n = new N();
      n = new N();
      count = 2;
      send n, eGo;
      count = 9;
    }
  }
}
init-condition forall (m: Main) :: m.count > 0;
init-condition forall (m: Main) :: m.count == 1;
invariant few: forall (m: Main) :: m.count < 9;
test tc [main=Main]: { Main, N };
