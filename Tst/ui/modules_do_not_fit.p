//@ mode: compile-fail

// Mistakes that are found when the modules are combined.
event eReq: int;
event eTick;
event eStop;

machine Timer {
    entry {
        announce eTick;
    }
}

machine Server(size: int) {
    on eReq do (n: int) {
        new Timer();
    }
    ignore eTick;
}

machine OtherSize(limit: int) {
    ignore eReq, eTick;
}

machine NoSize {
    ignore eReq, eTick;
}

machine Deaf(size: int) {
    ignore eStop;
}

// It takes 'eReq' in a function, with 'receive'.
machine Listener(size: int) {
    fun Wait() {
        receive {
            case eReq: (n: int) {
            }
        }
    }
    entry {
        Wait();
    }
    defer eTick;
}

machine Loud {
    entry {
        announce eStop;
    }
}

machine Client {
    entry {
        new Timer();
    }
}

machine Nobody {
    entry {}
}

machine Driver {
    entry {
        send new Server(3), eReq, 1;
        new Client();
    }
}

spec Requests observes eReq {
    ignore eReq;
}

spec Ticks observes eTick {
    ignore eTick;
}

spec Stops observes eStop {
    ignore eStop;
}

specs Inner = Ticks;
specs Outer = Requests, Inner; //~ ERROR E0401: 'Inner' is itself a group of specs
specs Unknown = Tick; //~ ERROR E0107: undefined spec/scenario monitor 'Tick'
specs NoSpec = Client; //~ ERROR E0401: 'Client' is not a spec or scenario monitor
specs Stopped = Ticks, Stops;

module Clients = { Client, Timer };
module Servers = { Server, Timer };
module System = union Clients, Servers;
module WithSpec = assert Ticks in Clients;

module Unbound = replace Srver with Listener in Servers; //~ ERROR E0107: the module has no machine 'Srver' to replace
module NotThere = replace Client with Listener in Servers; //~ ERROR E0107: the module has no machine 'Client' to replace
module NoMachine = replace Server with Lstener in Servers; //~ ERROR E0107: undefined machine 'Lstener'
module ASpec = replace Server with Ticks in Servers; //~ ERROR E0401: 'Ticks' is a spec, not a machine
module Parameters = replace Server with OtherSize in Servers; //~ ERROR E0401: 'OtherSize' cannot replace 'Server': it has the parameters (limit: int), and 'Server' has the parameters (size: int)
module NoParameters = replace Server with NoSize in Servers; //~ ERROR E0401: 'NoSize' cannot replace 'Server': it has no parameters, and 'Server' has the parameters (size: int)
module Misses = replace Server with Deaf in Servers;
module Fits = replace Server with Listener in Servers;
module TwoMeanings = union Servers, Fits; //~ ERROR E0402: interface 'Server' is bound in multiple modules being combined
module Twice = compose { Client, Timer }, { Driver, Timer }; //~ ERROR E0402: interface 'Timer' is bound in multiple modules being combined
module OnceEach = compose { Client }, { Driver };
module Watched = union WithSpec, { Timer }; //~ ERROR E0402: interface 'Timer' is bound in multiple modules being combined

test tcGroups {
    system System;
    main Driver;
    check Stopped; //~ ERROR E0401: monitor 'Stops' observes event 'eStop', which no machine in the monitored module can send or announce
    check Outer in Clients; //~ ERROR E0401: monitor 'Requests' observes event 'eReq', which no machine in the monitored module can send or announce
}

test tcParts {
    system System;
    main Driver;
    check Requests in Clients; //~ ERROR E0401: monitor 'Requests' observes event 'eReq', which no machine in the monitored module can send or announce
    check Ticks in Clients; //~ ERROR E0401: 'Ticks' observes 'eTick', which 'Timer' sends, and 'Timer' is not only in 'Clients' but also in another module of the system
    check Requests in { Listener }; //~ ERROR E0401: 'Listener' is not in the `system` of test 'tcParts'
    check Requests in WithSpec; //~ ERROR E0401: `in` only names machines, but this module also attaches specs with `assert`
}

test tcTwoMissing {
    system { Nobody }; //~ ERROR E0405: the `system` of test 'tcTwoMissing' has no 'Server', but 'Driver' creates one
    //~ ERROR E0405: the `system` of test 'tcTwoMissing' has no 'Client', but 'Driver' creates one
    main Driver;
}

test tcIncomplete {
    system { Client, Server }; //~ ERROR E0405: the `system` of test 'tcIncomplete' has no 'Timer', but 'Server' creates one
    main Driver;
    check Requests;
}

test tcTwice {
    system System;
    main Driver;
    check Ticks, Requests, Ticks; //~ ERROR E0401: the test already checks 'Ticks'
    check Requests in { Driver };
    check Requests in { Driver }; //~ ERROR E0401: the test already checks 'Requests'
}

test tcReplaced {
    system union { Driver, Client }, Fits;
    main Driver;
    // The name stands for the machine in the system.
    check Requests in union { Driver }, Fits;
    check Requests in union { Driver }, Servers; //~ ERROR E0401: the test already checks 'Requests'
}

test tcOther {
    system System;
    main Driver;
    check Requests in union { Driver }, Fits; //~ ERROR E0401: 'Server' stands for 'Listener' in this module, but for 'Server' in the `system` of test 'tcOther'
}

test tcNoDriver {
    system replace Client with Timer in { Client, Server, Timer };
    main Client; //~ ERROR E0401: 'Client' stands for 'Timer' in the `system`, so it cannot also be the driver
}

test tcWatched {
    system union { Driver, Server }, WithSpec; //~ ERROR E0401: `system` only names machines, but this module also attaches specs with `assert`
    main Driver;
}

test tcFewerEvents {
    system union System, (replace Loud with Nobody in { Loud });
    main Driver;
    check Stops; //~ ERROR E0401: monitor 'Stops' observes event 'eStop', which no machine in the monitored module can send or announce
}

test tcMisses {
    system union { Client, Driver }, Misses; //~ ERROR E0401: 'Deaf' cannot replace 'Server' in test 'tcMisses': 'Driver' sends it 'eReq', and 'Deaf' takes that in none of its states
    main Driver;
}
