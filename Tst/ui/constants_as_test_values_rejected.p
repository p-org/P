//@ mode: compile-fail

const N = 3;
const NAME = "three";
const SMALL = false;

machine M(n: int) {
    entry {}
}

test tcValues(n: int in [N, NAME, Missing], m: int in [SMALL], again: int in [3, N]) { //~ ERROR E0410: 'NAME' is not a constant of type 'int' or 'bool'
//~ ERROR E0410: 'Missing' is not a constant of type 'int' or 'bool'
//~ ERROR E0410: param value does not match declared type of 'm'
//~ ERROR E0410: duplicate value '3' in param 'again'
    system { M };
    main M(n + m + again);
}

test tcNone(n: int in [1, 2]) where (n > N) { //~ ERROR E0410: test 'tcNone' never runs: its condition excludes every combination of values
    system { M };
    main M(n);
}
