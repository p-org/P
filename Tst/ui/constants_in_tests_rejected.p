//@ mode: compile-fail

const N = 3;
const NAME = "three";
const SMALL = false;

machine M(n: int) {
    entry {}
}

test tcText(n: int in [1, 2]) where (n == NAME) { //~ ERROR E0201: incomparable types 'int' and 'string'
    system { M };
    main M(n);
}

test tcSame(N: int in [1, 2]) { //~ ERROR E0101: test parameter 'N' has the same name as a constant
    system { M };
    main M(N);
}
