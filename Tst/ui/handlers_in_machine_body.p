//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// A machine or spec with only one state does not have to name it.

event eRead: (from: machine, key: int);
event eValue: int;
event eStop;
event eLate;

machine Server {
    var store: map[int, int];
    var reads: int;

    // This is the entry code of the only state.
    entry {
        store[0] = 7;
    }

    on eRead do (r: (from: machine, key: int)) {
        reads = reads + 1;
        send r.from, eValue, Find(r.key);
    }
    on eStop do stop; // a function by name

    // Before or after the handlers.
    fun Find(key: int): int {
        if (key in store) {
            return store[key];
        }
        return 0 - 1;
    }

    fun stop() {
        raise halt;
    }

    defer eLate;
    ignore eValue;
    exit {
        store = default(map[int, int]);
    }
}

spec ReadsAreAnswered observes eRead, eValue {
    var open: int;

    on eRead do {
        open = open + 1;
    }
    on eValue do {
        assert open > 0;
        open = open - 1;
    }
}

machine Client(server: machine) {
    entry {
        send server, eRead, (from = this, key = 0);
        send server, eStop;
    }
    on idle do {}
    ignore eValue;
}

machine Main {
    entry {
        new Client(new Server());
    }
}

test tc {
  system { Main, Client, Server };
  main Main;
  check ReadsAreAnswered;
}
