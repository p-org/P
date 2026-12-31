//@ mode: compile-pass
//@ verify-fmt: true

// A model can use the names `none`, `idle`, `value` and `getOr` for its own things.

event idle: int;
event value;

enum Level { none, some }

machine M {
    var getOr: Level = none;

    start state S {
        entry {
            var x: Level = none;
            assert x == getOr && x == Level.none;
            send this, idle, 3;
            send this, value;
        }
        on idle do (n: int) { assert n == 3; }
        on value goto T;
    }

    state T {
        entry {
            receive { case idle (n: int) { } }
        }
        defer value;
        ignore idle;
    }
}

test tc { system { M }; main M; }
