/* This file contains three different model checking scenarios */

// assert the properties for the single client and single server scenario
test tcSingleClient {
  system union Client, Bank, { TestWithSingleClient };
  main TestWithSingleClient;
  check BankBalanceIsAlwaysCorrect, GuaranteedWithDrawProgress;
}

// assert the properties for the two clients and single server scenario
test tcMultipleClients {
  system union Client, Bank, { TestWithMultipleClients };
  main TestWithMultipleClients;
  check BankBalanceIsAlwaysCorrect, GuaranteedWithDrawProgress;
}

// assert the properties for the single client and single server scenario but with abstract server
 test tcAbstractServer {
   system union Client, AbstractBank, { TestWithSingleClient };
   main TestWithSingleClient;
   check BankBalanceIsAlwaysCorrect, GuaranteedWithDrawProgress;
 }

// test with a parameterized number of clients
test tcParameterizedMultipleClients(nClients_value: int in [2, 3, 4]) {
  system union Client, Bank, { TestWithConfig };
  main TestWithConfig;
  check BankBalanceIsAlwaysCorrect, GuaranteedWithDrawProgress;
  define nClients = nClients_value;
}
