//@ verify: fail
//@ check: skip
// Each message comes from the machine that runs the handler, not from the one that is served.

event eReq: Client;
event eResp;

machine Server {
    start state Serve {
        on eReq do (client) {
            send client, eResp;
        }
    }
}

machine Client {
    var server: Server;

    start state Ask {
        entry {
            send server, eReq, this;
        }
        ignore eResp;
    }
}

invariant answers: forall (e: eResp, c: Client) :: sent e && e targets c ==> e sentBy c;

test tc {
    system { Server, Client };
    main Client;
}
