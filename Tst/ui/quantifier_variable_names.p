//@ mode: compile-fail
// A variable of `forall` or `exists` cannot hide a constant, just like a parameter.

const LIMIT = 2;
event eGo: int;

machine Main {
    var sizes: set[int];

    entry {
        for (size in sizes)
            invariant forall new (LIMIT: eGo) :: LIMIT.payload == 1; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
            invariant forall new (LIMIT: event) :: LIMIT is eGo; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
        {
            send this, eGo, 1;
        }
    }
    ignore eGo;
}

pure below(n: int): bool = forall (LIMIT: int) :: LIMIT < n; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
invariant all_small: forall (m: Main, LIMIT: int) :: LIMIT in m.sizes ==> LIMIT < 9; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
invariant inside: forall (m: Main) :: exists (n: int, LIMIT: int) :: n < LIMIT; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
init forall (LIMIT: Main) :: LIMIT.sizes.size() == 0; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
axiom axiom_0: exists (LIMIT: Main) :: LIMIT == LIMIT; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
reachable some: exists (LIMIT: eGo) :: LIMIT.payload == 1; //~ ERROR E0101: quantifier variable 'LIMIT' has the same name as a constant
// A constant can be used, and other names are free.
invariant fine: forall (m: Main, limit: int) :: limit in m.sizes ==> limit < LIMIT;

test tc { system { Main }; main Main; }
