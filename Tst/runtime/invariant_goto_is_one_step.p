//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant agree: held
//@ expect-property: init-condition 1: held
// `goto`, the exit code and the entry code are one step, also in the setup. So no invariant and no
// init condition sees the time in between.
event eNext;
machine Main {
  var round: int;
  var open: bool;
  start state Boot { entry { round = 1; goto Odd; } }
  state Odd { entry { open = true; send this, eNext; } on eNext do { round = round + 1; goto Even; } exit { open = false; } }
  state Even { entry { open = true; if (round < 5) { send this, eNext; } } on eNext do { round = round + 1; goto Odd; } exit { open = false; } }
}
init-condition forall (m: Main) :: m is Odd && m.round == 1;
invariant agree: forall (m: Main) :: m.open && (m is Odd <==> m.round % 2 == 1);
test tc { system { Main }; main Main; }
