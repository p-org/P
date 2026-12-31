//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding
//@ schedules: 20
//@ max-steps: 300
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: 'low' is false
// Ten machines send all the time, so in a random run some handler is nearly always paused. The
// checker lets the paused handlers finish on a copy and evaluates the invariant there.
event eTick; event eNoise;
machine N {
  var x: int;
  start state S {
    entry { send this, eTick; }
    on eTick do {
      send this, eNoise; send this, eNoise; send this, eNoise; send this, eNoise;
      x = x + 1;
      send this, eNoise; send this, eNoise; send this, eNoise;
      if (x < 4) { send this, eTick; }
    }
    ignore eNoise;
  }
}
machine Main {
  start state S { entry { var i: int; while (i < 10) { new N(); i = i + 1; } } }
}
spec W observes eNoise { start state S { ignore eNoise; } }
invariant low: forall (n: N) :: n.x < 3;
test tc [main=Main]: assert W in { Main, N };
