//@ mode: lint
//@ verify-lsp: true
// A field without a default value needs one on every way through the states to its first use.

event eSetup: Server;
event eGo;
event eTick;
event eRaised;
event eAny: machine;

machine Server {
    start state Init {
        ignore eGo;
    }
}

machine Driver {
    start state Init {
        entry {
            for (c in {new Skips(), new Raises(), new Helpers(), new Leaves(), new Acts()}) {
                send c, eSetup, new Server();
                send c, eGo;
                send c, eTick;
            }
            announce eAny, this;
        }
    }
}

// One of the ways into `Ready` does not assign it.
machine Skips {
    var server: Server;
    var never: machine;

    start state Init {
        on eSetup do (s: Server) {
            server = s;
            goto Ready;
        }
        on eTick goto Ready;
        ignore eGo;
    }

    state Ready {
        entry {
            send server, eGo; //~ WARN L0104: 'server' may have no value here
        }
        on eGo do {
            send never, eGo; //~ WARN L0104: 'never' may have no value here
            send server, eGo;
        }
        ignore eTick, eSetup;
    }
}

// The raised event runs a handler before the entry code has assigned the field.
machine Raises {
    var early: machine;
    var late: machine;
    var unknown: machine;

    start state Init {
        entry {
            early = this;
            if ($) {
                raise eRaised;
            }
            if ($) {
                var e = eSetup;
                raise e, new Server();
            }
            late = this;
            unknown = this;
        }
        on eRaised do {
            send early, eGo;
            send late, eGo; //~ WARN L0104: 'late' may have no value here
        }
        on eSetup do (s: Server) {
            print f"{unknown}"; //~ WARN L0104: 'unknown' may have no value here
        }
        ignore eGo, eTick;
    }
}

// A function that the code calls assigns it only sometimes, or reads it too early.
machine Helpers {
    var some: machine;
    var both: machine;
    var needed: machine;

    fun maybe() {
        if ($) {
            some = this;
            both = this;
            return;
        }
        both = new Server();
    }

    fun use(): machine {
        return needed; //~ WARN L0104: 'needed' may have no value here
    }

    start state Init {
        entry {
            var m: machine;
            maybe();
            send both, eGo;
            send some, eGo; //~ WARN L0104: 'some' may have no value here
            m = use();
            needed = m;
            send use(), eGo;
        }
        ignore eGo, eTick, eSetup;
    }
}

// Exit code and the code of a transition run before the entry code of the next state.
machine Leaves {
    var inExit: machine;
    var inEntry: machine;
    var atExit: machine;

    start state Init {
        on eGo goto Next with {
            send inExit, eGo;
            send inEntry, eGo; //~ WARN L0104: 'inEntry' may have no value here
        }
        exit {
            inExit = this;
            print f"{atExit}"; //~ WARN L0104: 'atExit' may have no value here
        }
        ignore eTick, eSetup;
    }

    state Next {
        entry {
            inEntry = this;
            atExit = inExit;
        }
        on eTick goto Init;
        ignore eGo, eSetup;
    }
}

// An action runs at any time after the entry code.
machine Acts {
    var ready: machine;
    var other: machine;
    var asked: machine;

    start state Init {
        entry {
            ready = this;
        }
        action use when ready == this {
            send other, eGo; //~ WARN L0104: 'other' may have no value here
        }
        action assign when asked == this { //~ WARN L0104: 'asked' may have no value here
            other = this;
            asked = this;
        }
        ignore eGo, eTick, eSetup;
    }
}

spec Order observes eAny {
    var first: machine;
    var last: machine;

    start state Init {
        on eAny do (m: machine) {
            first = m;
            goto Next;
        }
    }

    state Next {
        on eAny do (m: machine) {
            assert m == first;
            assert m != last; //~ WARN L0104: 'last' may have no value here
            last = m;
        }
    }
}

test tc {
    system { Driver, Server, Skips, Raises, Helpers, Leaves, Acts };
    main Driver;
    check Order;
}
