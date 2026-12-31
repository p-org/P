//@ verify: pass
//@ check: pass
// Who sent a message.

event eReq: Client;
event eResp;
event eNote: int;

const server: Server;

machine Server {
    start state Serve {
        on eReq do (client) {
            send client, eResp;
        }
        ignore eNote;
    }
}

machine Client {
    var asked: bool;

    start state Ask {
        entry {
            if (!asked) {
                asked = true;
                send server, eReq, this;
            }
        }
        on eResp do {
            send server, eNote, 1;
        }
    }
}

init server is Server;
init forall (c: Client) :: !c.asked;

theorem who {
    invariant requests: forall (e: eReq) :: sent e ==> e sentBy e.payload && e targets server;
    invariant clients: forall (e: eReq) :: sent e ==> e.payload is Client;
    invariant answers: forall (e: eResp) :: sent e ==> e sentBy server;
    invariant order: forall (n: eNote) :: sent n ==> !(n sentBy server) && n targets server;
    invariant kinds: forall (e: eNote) :: sent e ==> exists (c: Client) :: e sentBy c;
    invariant receivers: forall (e: eResp) :: sent e ==> exists (c: Client) :: e targets c;
    invariant one: server is Server;
}

proof {
    prove who;
    prove default;
}

machine Driver {
    start state S {
        entry {
            var s = new Server();
            define server = s;
            new Client();
            new Client();
        }
    }
}

test tc {
    system { Driver, Server, Client };
    main Driver;
}
