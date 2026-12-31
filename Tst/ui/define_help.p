//@ mode: compile-fail
// What the errors about definitions suggest.
event eGo;
pure weight(n: int): int;
pure twice(n: int): int = 2 * n;
const top: int;
const bottom: int = 0;

fun helper(n: int): int {
    return n;
}

machine Driver {
    start state Init {
        entry {
            define weight = 3; //~ ERROR E0202: 'weight' is a function; name its parameters
            //~ HELP write `define weight(n) = ...;`
            define top() = 3; //~ ERROR E0202: 'top' is a constant, without parameters
            //~ HELP write `define top = ...;`
            define twice(n) = n; //~ ERROR E0413: 'twice' has a body already, and proofs use that one
            define bottom = 1; //~ ERROR E0413: 'bottom' has a value already
            //~ HELP declare it as `const bottom: <type>;` if each test gives it a value
            define helper(n) = n; //~ ERROR E0413: 'helper' is a `fun`; only `pure` functions can be defined here
            define wait(n) = n; //~ ERROR E0105: there is no `pure` function and no constant 'wait'
            //~ HELP declare it outside the machines: `pure wait(n: <type>): <type>;`
            define many = 1; //~ ERROR E0105: there is no `pure` function and no constant 'many'
            //~ HELP a variable is declared with `var`
            define weight(n) = helper(n); //~ ERROR E0413: a definition can call only `pure` functions, and 'helper' is a `fun`
            //~ HELP call it first, `var x = ...;`, and use the variable here
            define top = weight; //~ ERROR E0102: undefined identifier 'weight'
            //~ HELP this is a function; write `weight(n)`
            if (top() > 1) { //~ ERROR E0105: undefined function 'top'
            //~ HELP this is a constant; write it without parentheses
                send this, eGo;
            }
        }
        ignore eGo;
    }
}
