test tcSaneUserUsingCoffeeMachine {
  system union { TestWithSaneUser }, EspressoMachine, Users;
  main TestWithSaneUser;
  check EspressoMachineModesOfOperation;
}

test tcCrazyUserUsingCoffeeMachine {
  system union { TestWithCrazyUser }, EspressoMachine, Users;
  main TestWithCrazyUser;
  check EspressoMachineModesOfOperation;
}

// BASIC PARAMETER TESTS

// test with a parameterized number of operations for the crazy user
test tcCrazyUserParamOps(nOps_value: int in [4, 5, 6]) {
  system union EspressoMachine, Users, { TestWithConfig };
  main TestWithConfig;
  check EspressoMachineModesOfOperation;
  define nOps = nOps_value;
}

// MULTI-PARAMETER TESTS

// Test multiple users, each with their own coffee machine, with varying operations
test tcMultiUserOperations(nUsers_value: int in [1, 2, 3], nOps_value: int in [3, 5, 7]) {
  system union EspressoMachine, Users, { TestWithMultipleUsers };
  main TestWithMultipleUsers;
  check EspressoMachineModesOfOperation;
  define nUsers = nUsers_value;
  define nOps = nOps_value;
}

// Test resource constraints with different levels
test tcResourceConstraints(waterLevel_value: int in [0, 25, 50, 100], beanLevel_value: int in [0, 25, 50]) {
  system union EspressoMachine, Users, { TestWithResourceConstraints };
  main TestWithResourceConstraints;
  check EspressoMachineModesOfOperation;
  define waterLevel = waterLevel_value;
  define beanLevel = beanLevel_value;
}

// BOOLEAN PARAMETER TESTS

// Test boolean configurations
test tcBooleanConfigs(enableSteamer_value: bool in [true, false], cleaningMode_value: bool in [true, false]) {
  system union EspressoMachine, Users, { TestWithMixedConfiguration, SteamerTestUser };
  main TestWithMixedConfiguration;
  check EspressoMachineModesOfOperation;
  define enableSteamer = enableSteamer_value;
  define cleaningMode = cleaningMode_value;
}

