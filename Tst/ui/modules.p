//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// Comments, spacing and names of the forms around modules. 'specs', 'replace' and 'check' are not
// reserved words.

event eReq: int;
event eTick;

machine Timer(client: machine) {
    entry {
        send client, eTick;
    }
}

machine Server {
    on eReq do (n: int) {
    }
}

machine TestServer {
    ignore eReq;
}

machine Client(server: Server) {
    var specs: int;
    var replace: int;

    entry {
        specs = 1;
        replace = specs;
        send server, eReq, replace;
        new Timer(this);
    }
    ignore eTick;
}

machine Driver {
    entry {
        new Client(new Server());
    }
}

spec AtMost(most: int) observes eReq {
    on eReq do (n: int) {
        assert n <= most;
    }
}

spec Positive observes eReq {
    on eReq do (n: int) {
        assert n > 0;
    }
}

specs Safety = Positive, AtMost(3);
// about the group
specs /* a */ Limits /* b */ = /* c */ AtMost( /* d */ 1 /* e */ ) /* f */ , /* g */ AtMost(most=2) /* h */ ; // i
specs One=Positive;

module replace = { Client, Timer };
module Servers = { Server };
module Shared = union replace, { Server, Timer };
module Tested = replace Server with TestServer in Servers;
module Nested = union (replace /* a */ Server /* b */ with /* c */ TestServer /* d */ in /* e */ Servers), replace;

test tcGroups {
    system Shared;
    main Driver;
    check Safety, AtMost(4);
    check One in { Client };
    // 'Timer' is also in the other module, but it does not send 'eReq'.
    check AtMost(2) in replace;
}

test tcComments {
    system replace Server with TestServer in union Servers, replace;
    main Driver;
    check /* a */ Limits /* b */ , Positive /* c */ in /* d */ replace /* e */ ; // f
}

test tcNested {
    system Nested;
    main Driver;
    check Positive in union (replace Server with TestServer in Servers), { Client };
}
