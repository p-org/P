module ServingTests = { OneClientOneServerReliable,
                        OneClientThreeServersReliable,
                        OneClientThreeServersUnreliable,
                        OneClientFiveServersReliable,
                        OneClientFiveServersUnreliable,
                        TwoClientsThreeServersReliable,
                        TwoClientsThreeServersUnreliable,
                        ThreeClientsOneServerReliable};

test oneClientOneServerReliable {
  system union Server, Timer, Client, View, ServingTests;
  main OneClientOneServerReliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}

test oneClientThreeServersReliable {
  system union Server, Timer, Client, View, ServingTests;
  main OneClientThreeServersReliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}

test oneClientThreeServersUnreliable {
  system union Server, Timer, Client, View, ServingTests;
  main OneClientThreeServersUnreliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}

test oneClientFiveServersReliable {
  system union Server, Timer, Client, View, ServingTests;
  main OneClientFiveServersReliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}

test oneClientFiveServersUnreliable {
  system union Server, Timer, Client, View, ServingTests;
  main OneClientFiveServersUnreliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}

test threeClientsOneServerReliable {
  system union Server, Timer, Client, View, ServingTests;
  main ThreeClientsOneServerReliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}

test twoClientsThreeServersReliable {
  system union Server, Timer, Client, View, ServingTests;
  main TwoClientsThreeServersReliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}

test twoClientsThreeServersUnreliable {
  system union Server, Timer, Client, View, ServingTests;
  main TwoClientsThreeServersUnreliable;
  check SafetyOneLeader, SafetyLeaderCompleteness, SafetyStateMachine, SafetyLogMatching, LivenessClientsDone, LivenessProgress, SafetySynchronization;
}