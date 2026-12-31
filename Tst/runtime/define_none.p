//@ mode: check
//@ engines: bugfinding, pex
//@ expect: pass
// `none` is not a reserved word. A constant with this name hides the empty option, also if only the
// driver gives it a value.

const none: int;

machine Driver {
    start state Init {
        entry {
            define none = 3;
            var n = none;
            assert n == 3 && none + 1 == 4;
            assert {} != {none};
        }
    }
}

test tc {
    system { Driver };
    main Driver;
}
