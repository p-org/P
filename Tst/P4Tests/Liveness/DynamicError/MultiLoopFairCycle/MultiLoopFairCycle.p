// DynamicError: two-branch fair cycle keeps LivenessSpec permanently in hot state Waiting.
// Tests Emerson-Lei SCC fair-cycle detection (both branches of `$` stay in the hot SCC).

event eStep;
event eDone;
event eStop;

machine LoopWorker [buffer = queue] {
  start state Running {
    entry {
      send this, eStep;
    }
    on eStep do {
      if ($) {
        send this, eStep;
      } else {
        send this, eStep;
      }
    }
    // Nobody sends eStop, so eDone never comes.
    on eStop do {
      announce eDone;
    }
  }
}

spec LivenessSpec observes eStep, eDone {
  start hot state Waiting {
    ignore eStep;
    on eDone goto Done;
  }
  cold state Done {}
}

test tcMultiLoopFairCycle {
  system { LoopWorker };
  main LoopWorker;
  check LivenessSpec;
}
