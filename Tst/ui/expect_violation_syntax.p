//@ mode: compile-fail

machine Driver {
    start state Init { }
}

invariant fine: true;

test tcNoWord {
    system { Driver };
    main Driver;
    expect fine; //~ ERROR E0010: write `expect violation X;`, where `X` is the invariant or the spec
}

test tcNoName {
    system { Driver };
    main Driver;
    expect violation; //~ ERROR E0010: expected identifier, found ';'
}

test tcTwice {
    system { Driver };
    main Driver;
    expect violation fine;
    expect violation fine; //~ ERROR E0010: a test has only one `expect violation`
}

test tcList {
    system { Driver };
    main Driver;
    expect violation fine, fine; //~ ERROR E0010: a test expects only one violation
}

test tcNoColon {
    system { Driver };
    main Driver;
    reachable done true; //~ ERROR E0010: expected ':'
    expect violation fine;
}

test tcCode {
    system { Driver };
    main Driver;
    assert true; //~ ERROR E0010: a test contains only `system`, `main`, `check`, `define`, `reachable` and `expect violation`
}
