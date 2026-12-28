// DynamicError: two-branch fair cycle keeps LivenessSpec permanently in hot state Waiting.
// Tests Emerson-Lei SCC fair-cycle detection (both branches of `$` stay in the hot SCC).

event eStep;
event eDone;

machine LoopWorker {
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
  }
}

spec LivenessSpec observes eStep, eDone {
  start hot state Waiting {
    ignore eStep;
    on eDone goto Done;
  }
  cold state Done {}
}

test tcMultiLoopFairCycle [main=LoopWorker]:
  assert LivenessSpec in { LoopWorker };
