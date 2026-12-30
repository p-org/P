event eReq: machine; event eResp: int; event eRead; event eReadResp: int;
interface BankI() receives eReq; 
machine Bank receives eReq, eReadResp; sends eRead, eResp; { var d: Db;
  start state S { entry { d = new Db(this); send d, eRead; } on eReq do (c: machine) { send c, eResp, 1; } ignore eReadResp; } }
machine Db receives eRead; sends eReadResp; { var b: Bank; start state S { entry (x: Bank) { b = x; } on eRead do { send b, eReadResp, 1; } } }
machine Main receives eResp; { start state S { entry { var b: BankI; b = new BankI(); } ignore eResp; } }
module BankPlain = hidee eReadResp in { Bank, Db };
module BankIface = hidee eReadResp in { Bank -> BankI, Db };
test tcI [main=Main]: union BankIface, {Main};
