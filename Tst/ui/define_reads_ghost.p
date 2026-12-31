//@ mode: compile-fail
// A run of `p check` has no ghost variables, so a definition cannot take their values.

const top: int;

machine Driver {
    ghost var g: int;

    start state Init {
        entry {
            define top = g + 1; //~ ERROR E0452: concrete definition cannot read ghost variable 'g'
        }
    }
}

test tc {
    system { Driver };
    main Driver;
}
