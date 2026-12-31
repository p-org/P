//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// All forms of a test.

type tConfig = (servers: int, fast: bool);

enum Mode { SAFE, FAST }

event eReq: int;
event eResp: int;

machine Server {
    on eReq do (n: int) {
        announce eResp, n;
    }
}

machine Driver(config: tConfig, mode: Mode) {
    entry {
        var i: int;
        while (i < config.servers) {
            send new Server(), eReq, i;
            i = i + 1;
        }
    }
}

machine Simple {
    entry {
        send new Server(), eReq, 1;
    }
}

spec Answered(most: int) observes eReq, eResp {
    ignore eReq, eResp;
}

spec Quiet observes eResp {
    ignore eResp;
}

scenario Once observes eResp {
    start state Before {
        on eResp goto After;
    }
    cold state After {
        ignore eResp;
    }
}

module Servers = { Server };

module All = { Server, Simple, Driver };

fun Config(servers: int): tConfig {
    return (servers = servers, fast = servers > 1);
}

test tcOnlyMachines {
    system { Server, Simple };
    main Simple;
}

test tcNamedModule {
    system Servers;
    main Simple;
    check Quiet;
}

test tcAnyOrder {
    check Quiet, Once;
    main Simple;
    check Answered(2);
    system All;
}

test tcArguments {
    system union Servers, { Simple };
    main Driver(mode = FAST, config = Config(2));
    check Answered(most = 2), Answered(3), Quiet;
}

test tcOneParameter(servers: int in [1, 2, 3]) {
    system Servers;
    main Driver((servers = servers, fast = false), SAFE);
    check Answered(servers);
}

test tcSomeCombinations(servers: int in [1, 2, 3], fast: bool in [true, false], extra: int in [-1, 0]) where !fast || servers > 1 cover 2 {
    system Servers;
    main Driver((servers = servers, fast = fast), SAFE);
    check Answered(most = servers + extra);
}

// These words are names everywhere else.
fun system(check: int, where: int, cover: int): int {
    return check + where + cover;
}
