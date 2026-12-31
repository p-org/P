//@ mode: compile-fail
//@ verify-lsp: true

// An `assume` that no value satisfies would leave a test that never runs.

param n: int;
param m: int;

machine Main {
    start state Init {
        entry {
            assert n < 5 && m < 5;
        }
    }
}

machine Constant {
    start state Init {}
}

test param (n in [1, 2], m in [3]) assume n < m tcSome [main=Main]: { Main };

test param (n in [1, 2], m in [3]) assume n > m tcNone [main=Main]: { Main }; //~ ERROR E0410: test 'tcNone' never runs

test param (n in [1, 2], m in [3, 4]) assume n > m pairwise tcNonePairwise [main=Main]: { Main }; //~ ERROR E0410: test 'tcNonePairwise' never runs

test assume false tcConstant [main=Constant]: { Constant }; //~ ERROR E0410: test 'tcConstant' never runs
