//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// An action is a step that a machine can take whenever it is in that state and not busy.

event eReq: int;
event eResp: int;

fun Below(n: int, limit: int): bool {
    return n < limit;
}

machine Client {
    var server: machine;
    var next: int;
    var pending: set[int];

    start state Init {
        entry {
            server = new Server(this);
            goto Running;
        }
    }

    state Running {
        // One request at a time.
        action ask when Below(next, 3) && sizeof(pending) == 0 {
            var id: int;
            next = next + 1;
            id = choose(2) + next;
            pending += (id);
            send server, eReq, id;
        }

        fair action retry when sizeof(pending) > 0 {
            send server, eReq, next; // the server may get it twice
        }

        action giveUp {
            goto Done;
        }

        on eResp do (id: int) {
            pending -= id;
        }
    }

    state Done {
        ignore eResp;
    }
}

machine Server {
    var client: machine;

    start state S {
        entry (c: machine) {
            client = c;
        }

        on eReq do (id: int) {
            send client, eResp, id;
        }
    }
}

// Elsewhere the three words are ordinary names.
machine Main {
    var action: int;
    var fair: bool;

    start state when {
        entry {
            action = 1;
            fair = action == 1;
            new Client();
        }
    }
}

test tcAll [main = Main]: { Main, Client, Server };
