//@ mode: compile-fail

const A = B + 1;
const B = 2 * C;
const C = A; //~ ERROR E0214: the value of constant 'C' depends on itself
const SELF = SELF; //~ ERROR E0214: the value of constant 'SELF' depends on itself
const BIG = 9223372036854775807 + 1; //~ ERROR E0201: integer literal '9223372036854775807' is out of 32-bit signed range
const LARGE = 2147483647 * 2147483647 * 3; //~ ERROR E0214: a number is too large in the value of constant 'LARGE'
const ANY: any = 3;
const NEGATED = -(-9223372036854775807 - 1); //~ ERROR E0201: integer literal '9223372036854775807' is out of 32-bit signed range
const ZERO = 0;
const DIVIDED = 1 / ZERO; //~ ERROR E0214: division by zero in the value of constant 'DIVIDED'
const REST = 1 % ZERO; //~ ERROR E0214: division by zero in the value of constant 'REST'
const WRONG: string = 3; //~ ERROR E0201: type mismatch: expected 'string', found 'int'
const CALL = F(); //~ ERROR E0214: the value of constant 'CALL' must be a constant, such as a number, a string or an enum value
const RANDOM = choose(3); //~ ERROR E0214: the value of constant 'RANDOM' must be a constant, such as a number, a string or an enum value
const SUM = 1.5 + 2.0; //~ ERROR E0214: the value of constant 'SUM' must be a constant, such as a number, a string or an enum value
const JOINED = "a" + "b"; //~ ERROR E0214: the value of constant 'JOINED' must be a constant, such as a number, a string or an enum value
const PAIR = 1 + "b"; //~ ERROR E0201: incompatible operand types 'int' and 'string' for '+'
const UNKNOWN = MISSING; //~ ERROR E0102: undefined identifier 'MISSING'
const UNKNOWN_TOO: seq[int] = [MISSING]; //~ ERROR E0102: undefined identifier 'MISSING'
const NOTHING = []; //~ ERROR E0201: '[]' does not say what it holds, and nothing else here does
const MACHINE = this; //~ ERROR E0214: the value of constant 'MACHINE' must be a constant, such as a number, a string or an enum value
const N = 3;
const N = 4; //~ ERROR E0101: duplicate constant declaration 'N'
const TEXT = "three";

enum Color { RED, N } //~ ERROR E0101: duplicate enum element declaration 'N'
event eGo: int;
event ZERO; //~ ERROR E0101: duplicate event declaration 'ZERO'

fun F(): int { return 1; }
fun Hides(N: int) {} //~ ERROR E0101: parameter 'N' has the same name as a constant

machine M {
    var N: int = 1; //~ ERROR E0101: machine variable 'N' has the same name as a constant
    var fromVar: int = count; //~ ERROR E0214: the value of field 'fromVar' must be a constant, such as a number, a string or an enum value
    var count: int = 1 / 0; //~ ERROR E0214: division by zero in the value of field 'count'
    entry {
        var ZERO: int; //~ ERROR E0101: local variable 'ZERO' has the same name as a constant
        N = 4; //~ ERROR E0206: cannot assign to constant 'N'
        BIG = 4; //~ ERROR E0206: cannot assign to constant 'BIG'
        count = ANY; //~ ERROR E0201: type mismatch: expected 'int', found 'any'
        for (ZERO in 0 ..< 3) {} //~ ERROR E0101: 'ZERO' is already a constant; choose another name
        count = NN; //~ ERROR E0102: undefined identifier 'NN'
    }
    on eGo do (TEXT) {} //~ ERROR E0101: parameter 'TEXT' has the same name as a constant
}

test tcRange(n: int in [1, TEXT, NONE], m: bool in [ZERO]) where (n < SUM) {
    system { M };
    main M;
}
