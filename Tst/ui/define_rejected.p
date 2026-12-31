//@ mode: compile-fail
// A definition has the form of the declaration, and there is one for each name.

event eGo;
pure weight(n: int): int;
pure pair(a: int, b: string): bool;
pure twice(n: int): int = 2 * n;
const top: int;
const bottom: int = 0;
param many: int;
fun helper(n: int): int { return n; }
type tFoo;

machine M {
    var held: int;
    start state Init {
        entry {
            var here: int;
            define weight = 3; //~ ERROR E0202: 'weight' is a function; name its parameters
            define top() = 3; //~ ERROR E0202: 'top' is a constant, without parameters
            define pair(a) = true; //~ ERROR E0202: 'pair' is declared with 2 parameters, but this has 1
            define pair(a, b, c) = true; //~ ERROR E0202: 'pair' is declared with 2 parameters, but this has 3
            define weight(n: string) = 3; //~ ERROR E0201: 'n' has type 'int' in the declaration of 'weight', not 'string'
            define weight(n) = true; //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
            define pair(a, a) = true; //~ ERROR E0101: 'a' is already a parameter; choose another name
            define weight(here) = here; //~ ERROR E0101: 'here' is already a variable; choose another name
            define weight(held) = held; //~ ERROR E0101: 'held' is already a field; choose another name
            define weight(eGo) = 1; //~ ERROR E0101: 'eGo' is already an event; choose another name
            define pair(a, b) = a == b; //~ ERROR E0201: incomparable types 'int' and 'string'
            define top = "three"; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
            define twice(n) = n; //~ ERROR E0413: 'twice' has a body already, and proofs use that one
            define bottom = 1; //~ ERROR E0413: 'bottom' has a value already
            define many = 1; //~ ERROR E0105: there is no `pure` function and no constant 'many'
            define helper(n) = n; //~ ERROR E0413: 'helper' is a `fun`; only `pure` functions can be defined here
            define here = 1; //~ ERROR E0105: there is no `pure` function and no constant 'here'
            define wait(n) = n; //~ ERROR E0105: there is no `pure` function and no constant 'wait'
            define tp = 1; //~ ERROR E0105: there is no `pure` function and no constant 'tp'
            define M = 1; //~ ERROR E0105: there is no `pure` function and no constant 'M'
            define eGo = 1; //~ ERROR E0105: there is no `pure` function and no constant 'eGo'
            define weight(n) = missing; //~ ERROR E0102: undefined identifier 'missing'
            define weight(n) = none; //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
        }
    }
}

test tcOne {
    system { M };
    main M;
    define weight(n) = n;
    define weight(m) = m + 1; //~ ERROR E0101: 'weight' is defined twice
    define top = held; //~ ERROR E0102: undefined identifier 'held'
    define wait = 2; //~ ERROR E0105: there is no `pure` function and no constant 'wait'
}
