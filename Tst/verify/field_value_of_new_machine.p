//@ verify: pass
//@ check: pass

// A machine that `new` creates starts with the values of its fields, whatever else it gets.

event ePing: int;

enum Color { RED, GREEN }

machine Plain {
    var count: int = 1;
    var color: Color = GREEN;
    var ids: set[int] = {3, 4};
    var note: (id: int, seen: bool) = (id = 2, seen = true);
    var other: int;
    ignore ePing;
}

machine WithEntry {
    var count: int = 2;
    var got: int;
    start state S {
        entry (n: int) {
            got = n;
            assert count == 2;
        }
        ignore ePing;
    }
}

machine WithParameter(limit: int) {
    var count: int = 3;
    ignore ePing;
}

machine Main {
    var is_done: bool;

    start state S {
        entry { send this, ePing, 1; }
        on ePing do {
            new Plain();
            new WithEntry(7);
            new WithParameter(8);
            var a = new Plain();
            var b = new WithEntry(5);
            var c = new WithParameter(4);
            is_done = true;
            send a, ePing, 1;
            send b, ePing, 1;
            send c, ePing, 1;
        }
    }
}

// So none of the others is there at the start.
init-condition forall (m: machine) :: m is Main;

invariant plain: forall (m: Plain) :: m.count == 1 && m.color == GREEN && 3 in m.ids && m.other == 0;
invariant plain_note: forall (m: Plain) :: m.note.id == 2 && m.note.seen;
invariant with_entry: forall (m: WithEntry) :: m.count == 2;
invariant with_parameter: forall (m: WithParameter) :: m.count == 3 && (m.limit == 8 || m.limit == 4);

test tc { system { Main, Plain, WithEntry, WithParameter }; main Main; }
