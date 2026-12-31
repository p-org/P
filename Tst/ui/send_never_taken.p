//@ mode: compile-fail
//@ verify-lsp: true
// The type of a target can say which machine it is. Then some state of that machine has to take
// the event.

event ePing;
event eData: int;
event eHandled;
event eDeferred;
event eIgnored;
event eReceived;
event eLeaves;
ghost event eGhost;

type tPeer = (node: Server, id: int);

machine Server {
    start state Init {
        on eHandled do {
            wait();
        }
        defer eDeferred;
        ignore eIgnored;
        on eLeaves goto Next;
    }

    state Next {
        ignore eHandled, eDeferred;
    }

    fun wait() {
        receive {
            case eReceived: {}
        }
    }
}

fun tell(node: Server, what: event) {
    send node, what;
}

fun tellPing(node: Server) {
    send node, ePing;
}

machine Client(server: Server) {
    var all: set[Server];
    var peers: map[int, tPeer];
    var next: option[Server];
    var other: machine;

    start state Init {
        entry {
            // Some state takes these.
            send server, eHandled;
            send server, eDeferred;
            send server, eIgnored;
            send server, eReceived;
            send server, eLeaves;
            send server, halt;
            tell(server, eHandled);
            ghost send server, eGhost;

            send server, ePing; //~ ERROR E0316: 'Server' takes 'ePing' in none of its states
            send server, eData, 1; //~ ERROR E0316: 'Server' takes 'eData' in none of its states
            send peers[0].node, ePing; //~ ERROR E0316: 'Server' takes 'ePing'
            send all all, ePing; //~ ERROR E0316: 'Server' takes 'ePing'
            for (s in all) {
                send s, ePing; //~ ERROR E0316: 'Server' takes 'ePing'
            }
            if (var s = next) {
                send s, ePing; //~ ERROR E0316: 'Server' takes 'ePing'
            }
            send new Server(), ePing; //~ ERROR E0316: 'Server' takes 'ePing'
            send this, eHandled; //~ ERROR E0316: 'Client' takes 'eHandled' in none of its states
            tell(server, ePing); //~ ERROR E0316: 'Server' takes 'ePing'
            //~ HELP handle 'ePing' in 'Server', or `ignore` it there
            tellPing(server); //~ ERROR E0316: 'Server' takes 'ePing'

            // Any machine can be behind this one.
            other = server;
            send other, ePing;
            send server as machine, ePing; //~ ERROR E0316: 'Server' takes 'ePing'
        }
        ignore ePing;
    }
}

machine Driver {
    start state Init {
        entry {
            var client: machine = new Client(new Server());
            send client, eHandled;
        }
    }
}

test tc {
    system { Driver, Client, Server };
    main Driver;
}
