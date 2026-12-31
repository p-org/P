//@ mode: compile-fail
//@ verify-lsp: true

// The value of a field follows the same rule as an assignment: only ghost code sees ghost events.

ghost event eProof: int;
event eReal;

machine Main {
    var seen: event = eProof; //~ ERROR E0452: concrete field value cannot reference ghost event 'eProof'
    ghost var last: event = eProof;
    var next = eReal;
    ghost var steps = 0;

    start state S {
        entry {
            ghost var before = steps;
            steps = before + 1;
            var copy = steps; //~ ERROR E0452: cannot read ghost variable 'steps'
        }
        ignore eReal;
    }
}
