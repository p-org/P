//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex

// Every run of a parameterised test uses values from its lists that the `assume` allows.

param n: int;
param m: int;
param strict: bool;

machine Main {
    start state Init {
        entry {
            assert n == 1 || n == -2;
            assert m == 3 || m == 4;
            assert n + m < 5;
        }
    }
}

machine Strict {
    start state Init {
        entry {
            assert strict;
        }
    }
}

test param (n in [1, -2], m in [3, 4]) assume n + m < 5 tcAll [main=Main]: { Main };
test param (n in [1, -2], m in [3]) (1 wise) tcOneWise [main=Main]: { Main };
// Strict does not read n and m, and Main does not read strict.
test param (strict in [true]) tcStrict [main=Strict]: { Strict };
