//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding
//@ schedules: 1
//@ max-steps: 300
//@ verify-replay: false
//@ verify-shrink: false
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: 'closed' is false
// Twelve machines send all the time, so in a random run some handler is nearly always paused. The
// door is open for one step only. So the checker has to let the paused handlers finish on a copy,
// and evaluate the invariant there.
event eTick; event eNoise; event eClose;
machine N {
  start state S {
    entry { send this, eTick; }
    on eTick do {
      send this, eNoise; send this, eNoise; send this, eNoise; send this, eNoise;
      send this, eNoise; send this, eNoise; send this, eNoise;
      send this, eTick;
    }
    ignore eNoise;
  }
}
machine Door {
  var open: bool;
  var ticks: int;
  start state S {
    entry { send this, eTick; }
    on eTick do {
      ticks = ticks + 1;
      if (ticks < 10) { send this, eTick; return; }
      send this, eClose;
      open = true;
    }
    on eClose do { open = false; }
  }
}
machine Main {
  start state S { entry { var i: int; while (i < 12) { new N(); i = i + 1; } new Door(); } }
}
spec W observes eNoise { start state S { ignore eNoise; } }
invariant closed: forall (d: Door) :: !d.open;
test tc {
  system { Main, N, Door };
  main Main;
  check W;
}
