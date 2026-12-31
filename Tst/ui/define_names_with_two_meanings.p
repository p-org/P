//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true
// A function and a constant can have the same name, because every use shows which one is meant.
event eGo;
const limit: int;
pure limit(n: int): int;
const size: int;
pure size(n: int): int;

machine Driver {
    start state Init {
        entry {
            define limit(n) = n + limit;
            define size = 4;
            assert limit(1) == 4 && size(1) == size;
        }
    }
}

test tcOne {
    system { Driver };
    main Driver;
    define size(n) = n + 3;
    define limit = 3;
}
