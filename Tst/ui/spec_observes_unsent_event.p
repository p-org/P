//@ mode: compile-fail
//@ verify-lsp: true

// A spec that observes an event its module can never send would check nothing.

event eReq: int;
event eResp: int;
event eDone;
event eLocal;

// Sends whatever the caller names, so what it sends depends on the calling machine.
fun sendTo(target: machine, e: event, v: int) {
    send target, e, v;
}

machine Client {
    start state Run {
        entry (server: machine) {
            sendTo(server, eReq, 1);
        }
        ignore eResp;
    }

    // Never called, so it sends nothing.
    fun unused() {
        announce eDone;
    }
}

machine Server {
    start state Serve {
        on eReq do (v: int) {
            sendTo(this, eResp, v);
        }
        on eResp do {
            raise eLocal;
        }
        ignore eLocal;
    }
}

machine Driver {
    start state Init {
        entry {
            var server: machine;
            server = new Server();
            new Client(server);
        }
    }
}

spec Responses observes eReq, eResp {
    start state S { ignore eReq, eResp; }
}

spec Finished observes eReq, eDone {
    start state S { ignore eReq, eDone; }
}

spec Local observes eLocal {
    start state S { ignore eLocal; }
}

module Clients = { Client };
module Servers = { Server };

// Only Server sends eResp, and it is outside the module that `assert` names.
test tcOtherModule [main=Driver]:
    union (assert Responses in Clients), Servers, { Driver }; //~ ERROR E0401: monitor 'Responses' observes event 'eResp', which no machine

test tcNeverCalled [main=Driver]:
    assert Finished in { Driver, Client, Server }; //~ ERROR E0401: monitor 'Finished' observes event 'eDone'

// `raise` stays inside the machine: a spec never sees it.
test tcOnlyRaised [main=Driver]:
    assert Local in { Driver, Client, Server }; //~ ERROR E0401: monitor 'Local' observes event 'eLocal'

test tcSent [main=Driver]:
    assert Responses in { Driver, Client, Server };
