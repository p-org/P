//@ mode: compile-fail

enum Color { RED, GREEN }

enum Light { GREEN, OFF }

type tPair = (x: int, y: int);

const MAX = if (true) 1 else 2; //~ ERROR E0214: the value of constant 'MAX' must be a constant, such as a number, a string or an enum value
const PAIR = (x = 1, y = 2);
const WRONG = PAIR with (z = 1); //~ ERROR E0205: unknown field 'z' on named tuple
const NOT_CONSTANT = PAIR with (x = choose(2)); //~ ERROR E0214: the value of constant 'NOT_CONSTANT' must be a constant, such as a number, a string or an enum value
// Only one error for each: this is no constant, whatever 'missing' is.
const CALL = PAIR with (x = missing()); //~ ERROR E0214: the value of constant 'CALL' must be a constant, such as a number, a string or an enum value
const TEXT = f"{missing}"; //~ ERROR E0214: the value of constant 'TEXT' must be a constant, such as a number, a string or an enum value
const CYCLE = PAIR with (x = CYCLE.y); //~ ERROR E0214: the value of constant 'CYCLE' depends on itself

event ePair: tPair;

machine Main {
    var pair: tPair;
    var items: seq[int];
    var text: string;

    entry {
        var x: int;
        var c: Color;
        x = if (x) 1 else 2; //~ ERROR E0201: type mismatch: expected 'bool', found 'int'
        x = if (x > 1) 1 else "a"; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        x = if (x > 1) "a" else 1; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        x = if (x > 1) "a" else "b"; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        x = if (x > 1) {1} else {2}; //~ ERROR E0201: type mismatch: expected 'int', found 'set[int]'
        //~ ERROR E0201: type mismatch: expected 'int', found 'set[int]'
        x = if (x > 1) 1 else {2}; //~ ERROR E0201: type mismatch: expected 'int', found 'set[int]'
        x = if (x > 1) {1} else 2; //~ ERROR E0201: type mismatch: expected 'int', found 'set[int]'
        x = sizeof(if (x > 1) [] else []); //~ ERROR E0201: '[]' does not say what it holds, and nothing else here does
        x = if (x > 1) Nothing() else 2; //~ ERROR E0201: type mismatch: expected 'int', found 'null'
        c = if (x > 1) OFF else RED; //~ ERROR E0201: type mismatch: expected 'Color', found 'Light'
        c = if (x > 1) GREEN else Light.GREEN; //~ ERROR E0201: type mismatch: expected 'Color', found 'Light'
        if ((if (x > 1) GREEN else GREEN) == c) {}
        if ((if (x > 1) 1 else "a") == x) {} //~ ERROR E0201: type mismatch: this has type 'string', but the value before `else` has type 'int'
        x = sizeof(if (x > 1) items else text); //~ ERROR E0201: type mismatch: this has type 'string', but the value before `else` has type 'seq[int]'
        x = if (x > 1) items else text; //~ ERROR E0201: type mismatch: expected 'int', found 'seq[int]'
        //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        x = if (missing) also else this_too; //~ ERROR E0102: undefined identifier 'missing'
        //~ ERROR E0102: undefined identifier 'also'
        //~ ERROR E0102: undefined identifier 'this_too'
        pair = pair with (z = 1); //~ ERROR E0205: unknown field 'z' on named tuple
        pair = pair with (xx = 1); //~ ERROR E0205: unknown field 'xx' on named tuple
        pair = pair with (x = 1, y = 2, x = 3); //~ ERROR E0101: field 'x' has two values
        pair = pair with (x = "a", y = missing); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        //~ ERROR E0102: undefined identifier 'missing'
        pair = items with (x = 1); //~ ERROR E0205: `with` needs a named tuple, but this has type 'seq[int]'
        pair = (1, 2) with (x = 1); //~ ERROR E0205: `with` needs a named tuple, but this has type '(int, int)'
        pair = missing with (x = 1); //~ ERROR E0102: undefined identifier 'missing'
        items = pair with (x = 1); //~ ERROR E0201: type mismatch: expected 'seq[int]', found '(x: int, y: int)'
        text = f"{missing} {if (x) 1 else 2}"; //~ ERROR E0102: undefined identifier 'missing'
        //~ ERROR E0201: type mismatch: expected 'bool', found 'int'
        text = f"{x}" + 1; //~ ERROR E0201: incompatible operand types 'string' and 'int' for '+'
        x = f"{x}"; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        send this, ePair, pair with (x = true); //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
    }

    fun Nothing() {}
}
