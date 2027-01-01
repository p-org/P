test tcTest_FailureDetector {
  system union { TestMultipleClients }, FailureDetector, FailureInjector.FailureInjector;
  main TestMultipleClients;
  check ReliableFailureDetector;
}

// Test case that ensures clients don't outnumber nodes for better monitoring distribution
test tcTest_BalancedLoad(numNodes_value: int in [3, 4, 5], numClients_value: int in [2, 3, 4]) where numClients_value <= numNodes_value {
  system union { TestWithConfig }, FailureDetector, FailureInjector.FailureInjector;
  main TestWithConfig;
  check ReliableFailureDetector;
  define numNodes = numNodes_value;
  define numClients = numClients_value;
}