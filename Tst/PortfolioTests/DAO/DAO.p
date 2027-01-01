event eNext;

machine DAO(driver: machine, BALANCE: int, amount: int) [buffer = queue] {
  var pc : int;
  var bankBalance : int;
  var stackCount : int;
  var malloryBalance : int;
  var attack : int;

  start state Init {
    entry {
      pc = 0;
      bankBalance = BALANCE;
      attack = 3;
    }
    on eNext do {
      // withdraw
      if (pc == 0 && (bankBalance >= amount)) {
        pc = 1;
        stackCount = stackCount + 1;
        send driver, eNext;
      }
      else if (pc == 1) {
        // dispense
        malloryBalance = malloryBalance + amount;
        if (attack > 0) {
          attack = attack - 1;
          stackCount = stackCount + 1;
          pc = 0;
        } else {
          pc = 2;
        }
        send driver, eNext;
      }
      else if (pc == 2 && (stackCount > 0)) {
        // update bank balance
        bankBalance = bankBalance - amount;
        stackCount = stackCount - 1;
        send driver, eNext;
      }
    }
  }
}
machine Main [buffer = queue] {
  var dao : machine;
  start state Init {
    entry {
      dao = new DAO(driver=this, BALANCE=500, amount=5);
      send dao, eNext;
    }
    on eNext do {
     send dao, eNext;
    }
  }
}
