//@ mode: lint

// A project without a spec has nothing to check, so there is no warning.

machine Driver {
    entry {}
}

test tcNoSpec {
    system { Driver };
    main Driver;
}
