//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding
//@ schedules: 20
//@ max-steps: 300
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: 'low' is false
//@ verify-replay: false
//@ verify-shrink: false
// As invariant_when_all_are_busy.p, with actions: some action is paused nearly all the time, and the
// checker finishes the paused ones on a copy. It must not start new ones there.
event eNoise;
spec W observes eNoise { start state S { ignore eNoise; } }
machine N(sink: Sink) {
  var x: int;
  start state S {
    action work when x < 4 {
      for (i in 0 ..< 6) { send sink, eNoise; }
      x = x + 1;
      for (i in 0 ..< 6) { send sink, eNoise; }
    }
  }
}
machine Sink { start state S { ignore eNoise; } }
machine Main { start state S { entry { var s: Sink = new Sink(); for (i in 0 ..< 10) { new N(s); } } } }
invariant low: forall (n: N) :: n.x < 3;
test tc { system { Main, N, Sink }; main Main; check W; }
