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

// asserts the liveness monitor along with the default properties
test tcMultipleClientsWithFailure {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { MultipleClientsWithFailure };
  main MultipleClientsWithFailure;
  check Progress;
}

// parametric testing of all parameters
test tcParametricTests(pNumClients_value: int in [2, 3], pNumParticipants_value: int in [3, 4, 5], pNumTransPerClient_value: int in [1, 2], pFailParticipants_value: int in [0, 1]) where pNumParticipants_value > pNumClients_value && pFailParticipants_value < pNumParticipants_value/2 cover 2 {
  system union TwoPhaseCommit, TwoPCClient, FailureInjector.FailureInjector, { TestWithConfig };
  main TestWithConfig;
  check AtomicityInvariant, Progress;
  define pNumClients = pNumClients_value;
  define pNumParticipants = pNumParticipants_value;
  define pNumTransPerClient = pNumTransPerClient_value;
  define pFailParticipants = pFailParticipants_value;
}
