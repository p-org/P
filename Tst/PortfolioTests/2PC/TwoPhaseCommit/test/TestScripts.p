// original
// checks that all events are handled correctly and also the local assertions in the P machines.
test tcSingleClientNoFailure {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { SingleClientNoFailure };
  main SingleClientNoFailure;
}

// asserts the liveness monitor along with the default properties
test tcMultipleClientsNoFailure {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { MultipleClientsNoFailure };
  main MultipleClientsNoFailure;
  check AtomicityInvariant, Progress;
}

// A participant can fail. A client that reads from it waits for ever.
test tcMultipleClientsWithFailure {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { MultipleClientsWithFailure };
  main MultipleClientsWithFailure;
  check AtomicityInvariant, Progress;
}

// more data
// checks that all events are handled correctly and also the local assertions in the P machines.
test tcSingleClientNoFailureMoreData {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { SingleClientNoFailureMoreData };
  main SingleClientNoFailureMoreData;
}

// asserts the liveness monitor along with the default properties
test tcMultipleClientsNoFailureMoreData {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { MultipleClientsNoFailureMoreData };
  main MultipleClientsNoFailureMoreData;
  check AtomicityInvariant, Progress;
}

// A participant can fail. A client that reads from it waits for ever.
test tcMultipleClientsWithFailureMoreData {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { MultipleClientsWithFailureMoreData };
  main MultipleClientsWithFailureMoreData;
  check AtomicityInvariant, Progress;
}

// more participants
// checks that all events are handled correctly and also the local assertions in the P machines.
test tcSingleClientNoFailureMoreParticipants {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { SingleClientNoFailureMoreParticipants };
  main SingleClientNoFailureMoreParticipants;
}

// asserts the liveness monitor along with the default properties
test tcMultipleClientsNoFailureMoreParticipants {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { MultipleClientsNoFailureMoreParticipants };
  main MultipleClientsNoFailureMoreParticipants;
  check AtomicityInvariant, Progress;
}

// A participant can fail. A client that reads from it waits for ever.
test tcMultipleClientsWithFailureMoreParticipants {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { MultipleClientsWithFailureMoreParticipants };
  main MultipleClientsWithFailureMoreParticipants;
  check AtomicityInvariant, Progress;
}
