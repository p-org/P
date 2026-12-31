//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true
// A program can use everything before it is declared.

test tcAll {
    system { Server };
    main Driver(rounds = limit);
    check Growing(from = first());
}

invariant small: forall (s: Server) :: s.seen <= limit && !isBig(s.last.count);

machine Driver(rounds: Count) {
    start state S {
        entry {
            var server = new Server();
            for (i in 0 ..< rounds) {
                send server, eGo, (count = i, color = RED);
            }
        }
    }
}

spec Growing(from: int) observes eGo {
    var last: int;

    start state S {
        entry {
            last = from - 1;
        }
        on eGo do (x) {
            assert x.count > last && x.color == RED;
            last = x.count;
        }
    }
}

machine Server {
    var seen: int;
    var last: Row;

    start state S {
        on eGo do (x) {
            seen += 1;
            last = x;
            goto Told, x.count;
        }
        on eStop do Stop;
    }

    state Told {
        entry (count: Count) {
            if (count == limit) {
                raise eStop, last;
            }
        }
        on eGo goto S with (x) {
            last = x;
        }
        on eStop do Stop;
    }

    fun Stop(row: Row) {
        last = row;
    }
}

fun first(): int {
    return 0;
}

pure isBig(x: int): bool = x > limit;

event eGo: Row;
event eStop: Row;
type Row = (count: Count, color: Color);
type Count = int;

enum Color { RED, GREEN }

const limit = 3;
