//@ mode: compile-fail
//@ verify-fmt: true

// A machine that replaces another one has to take what the system of a test sends to it. What only
// the helpers of the old machine send does not matter: they are not created any more.
event eReq: int;
event eStop;
event eSaved;
event eNote;

machine Store(server: Server) {
    entry {
        send server, eSaved;
    }
}

machine Server(size: int) {
    entry {
        new Store(this);
    }
    on eReq do (n: int) {
    }
    ignore eStop, eSaved, eNote;
}

// It has no store, so it does not have to know 'eSaved'.
machine Small(size: int) {
    ignore eReq, eStop;
}

machine Deaf(size: int) {
    ignore eSaved;
}

// 'defer' and 'receive' are enough, in any state.
machine Slow(size: int) {
    start state Wait {
        entry {
            receive {
                case eReq (n: int) {
                }
            }
            goto Done;
        }
        defer eStop;
    }
    state Done {
        ignore eStop;
    }
}

fun Stop(server: Server) {
    send server, eStop;
}

fun Tell(target: machine) {
    send target, eNote;
}

machine Driver {
    entry {
        var server = new Server(1);
        send server, eReq, 1;
        Stop(server);
        send server, halt;
        // Any machine could be the target here, so only a run can tell.
        Tell(server);
    }
}

// Nothing creates it.
machine Other(server: Server) {
    entry {
        send server, eSaved;
    }
}

module System = { Driver, Server, Store };
module WithDeaf = replace Server with Deaf in System;

test tcReal {
    system System;
    main Driver;
}

test tcSmall {
    system replace Server with Small in System;
    main Driver;
}

test tcSlow {
    system replace Server with Slow in union System, { Other };
    main Driver;
}

test tcDeaf {
    system WithDeaf; //~ ERROR E0401: 'Deaf' cannot replace 'Server' in test 'tcDeaf': 'Driver' sends it 'eReq', and 'Deaf' takes that in none of its states
    //~ ERROR E0401: 'Deaf' cannot replace 'Server' in test 'tcDeaf': 'Driver' sends it 'eStop', and 'Deaf' takes that in none of its states
    main Driver;
}

// It is said once.
test tcDeafAgain {
    system WithDeaf;
    main Driver;
}

machine Keeper(server: Server) {
    entry {
        new Store(server);
    }
}

machine SecondDriver {
    entry {
        new Keeper(new Server(1));
    }
}

test tcStoreOfAnother {
    system union { SecondDriver, Keeper }, (replace Server with Small in { Server, Store }); //~ ERROR E0401: 'Small' cannot replace 'Server' in test 'tcStoreOfAnother': 'Store' sends it 'eSaved', and 'Small' takes that in none of its states
    main SecondDriver;
}

// Two replacements: the last one counts.
module Twice = replace Server with Small in (replace Server with Deaf in System);

test tcTwice {
    system Twice;
    main Driver;
}

// The new machine can be the one that sends the wrong event, and a binding is no different.
machine Echo(size: int) {
    entry {
        send new Partner(), eReq, 1;
    }
    ignore eReq, eStop;
}

machine Partner {
    ignore eReq;
}

machine DeafPartner {
    ignore eStop;
}

test tcSenderIsNew {
    system replace Server with Echo in { Driver, Server, DeafPartner -> Partner }; //~ ERROR E0401: 'DeafPartner' cannot replace 'Partner' in test 'tcSenderIsNew': 'Echo' sends it 'eReq', and 'DeafPartner' takes that in none of its states
    main Driver;
}

// One sender is named, the first one that a run can create.
machine Caller(server: Server) {
    entry {
        send server, eReq, 2;
    }
}

machine CallingDriver {
    entry {
        var server = new Server(1);
        new Caller(server);
        send server, eReq, 1;
    }
}

machine Mute(size: int) {
    ignore eStop;
}

test tcTwoSenders {
    system { CallingDriver, Caller, Mute -> Server }; //~ ERROR E0401: 'Mute' cannot replace 'Server' in test 'tcTwoSenders': 'CallingDriver' sends it 'eReq', and 'Mute' takes that in none of its states
    main CallingDriver;
}

// A test in the old form is checked by its runs only.
machine Stone(size: int) {
    ignore eNote;
}

test tcOldForm [main=Driver]: { Driver, Store, Stone -> Server };
