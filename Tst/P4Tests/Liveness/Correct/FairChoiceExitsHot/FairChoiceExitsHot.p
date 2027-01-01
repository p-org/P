// Correct: retry loop with fair choice `$$` eventually succeeds and moves monitor to cold state.
// Must NOT false-alarm as a liveness bug under weak choice fairness.

event eRetry;
event eSucceeded;

machine Retrier [buffer = queue] {
  start state Working {
    entry {
      send this, eRetry;
    }
    on eRetry do {
      if ($$) {
        announce eSucceeded;
        goto Finished;
      } else {
        send this, eRetry;
      }
    }
  }
  state Finished {}
}

spec EventuallySucceeds observes eSucceeded {
  start hot state Pending {
    on eSucceeded goto Done;
  }
  cold state Done {}
}

test tcFairChoiceExitsHot {
  system { Retrier };
  main Retrier;
  check EventuallySucceeds;
}
