//@ mode: lint

// Warnings about specs that no test checks, machines that nothing creates, and a replacement that
// takes its messages in fewer orders.
event eGo: int;

machine Bagged [buffer = bag] {
    ignore eGo;
}

machine Queued [buffer = queue] {
    ignore eGo;
}

machine BySender [buffer = perSender] {
    ignore eGo;
}

machine Plain {
    ignore eGo;
}

machine Spare {
    entry {
        new SpareHelper();
    }
}

machine SpareHelper {
    entry {}
}

machine OnlyInSecond {
    entry {}
}

machine Idle {
    entry {}
}

machine Driver {
    entry {
        send new Bagged(), eGo, 1;
        send new Queued(), eGo, 1;
    }
}

machine SecondDriver {
    entry {
        new OnlyInSecond();
        announce eGo, 1;
    }
}

spec Checked observes eGo {
    ignore eGo;
}

spec InGroup observes eGo {
    ignore eGo;
}

spec Forgotten observes eGo { //~ WARN: no test checks spec 'Forgotten'
    ignore eGo;
}

// A test in the old form checks this one.
spec InOldTest observes eGo {
    ignore eGo;
}

specs Group = InGroup;

module Machines = { Bagged, Queued, OnlyInSecond, SecondDriver };
module ToQueue = replace Bagged with Queued in { Bagged, Queued }; //~ WARN: 'Queued' takes its messages in fewer orders than 'Bagged', so tests with it can miss bugs
module ToSender = replace Bagged with BySender in { Bagged, Queued }; //~ WARN: 'BySender' takes its messages in fewer orders than 'Bagged', so tests with it can miss bugs
module SameKind = replace Queued with Queued in { Bagged, Queued };
module FewerOrders = replace Queued with Bagged in { Bagged, Queued };
module KindOfTheRun = replace Bagged with Plain in { Bagged, Queued };

test tcFirst {
    system union Machines, { Idle, Spare, SpareHelper }; //~ WARN: test 'tcFirst' never creates 'Spare', 'SpareHelper', 'Idle' from its `system`
    main Driver;
    check Checked;
}

test tcSecond {
    system union Machines, { Idle };
    main SecondDriver;
    check Group;
}

test tcOld {
  system { Driver, Bagged, Queued };
  main Driver;
  check InOldTest;
}
