//@ mode: compile-fail
// After something that is no declaration, the next one is read again. The first words of `lemma`,
// `theorem`, `proof`, `reachable` and `init` are not reserved, so they start a declaration only if
// what follows fits.

) //~ ERROR E0010: unexpected token ')' at top level
lemma after_stray {
    invariant a: 1 +; //~ ERROR E0010: expected expression, found ';'
}

) //~ ERROR E0010: unexpected token ')' at top level
theorem another {
    invariant b: 1 +; //~ ERROR E0010: expected expression, found ';'
}

) //~ ERROR E0010: unexpected token ')' at top level
proof named {
    prove ; //~ ERROR E0010: expected expression, found ';'
}

) //~ ERROR E0010: unexpected token ')' at top level
reachable c: 1 +; //~ ERROR E0010: expected expression, found ';'

) //~ ERROR E0010: unexpected token ')' at top level
init forall (n: int) :: 1 +; //~ ERROR E0010: expected expression, found ';'

// Here these words are names, and one error is enough.
) lemma + 1; //~ ERROR E0010: unexpected token ')' at top level
) proof = theorem; //~ ERROR E0010: unexpected token ')' at top level
) reachable(1); //~ ERROR E0010: unexpected token ')' at top level
) init = 3; //~ ERROR E0010: unexpected token ')' at top level
) init n; //~ ERROR E0010: unexpected token ')' at top level

machine Node {
    start state Init { }
}
