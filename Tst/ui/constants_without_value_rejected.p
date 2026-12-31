//@ mode: compile-fail
// A constant without a value is known only when a test runs, so what the compiler needs to know
// cannot depend on it.

event eGo;
const top: int;
const above = top + 1; //~ ERROR E0214: the value of constant 'above' must be known here, but each test gives this constant its own value
//~ HELP write a function and call it: `pure above(): <type> = ...;`
const list: seq[int] = [1, top]; //~ ERROR E0214: the value of constant 'list' must be known here, but each test gives this constant its own value
//~ HELP write a function and call it: `pure list(): seq[int] = ...;`
const text: string;
const top: int = 3; //~ ERROR E0101: duplicate constant declaration 'top'
pure weight(n: int): int;
enum tKind { top } //~ ERROR E0101: duplicate enum element declaration 'top'

machine M(n: int) {
    var field: int = top; //~ ERROR E0214: the value of field 'field' must be known here, but each test gives this constant its own value
    var other: int = weight(3); //~ ERROR E0214: the value of field 'other' must be a constant, such as a number, a string or an enum value
    start state Init {
        entry {
            var x: int;
            var top: int; //~ ERROR E0101: local variable 'top' has the same name as a constant
            x = top(); //~ ERROR E0105: undefined function 'top'
            x = weight; //~ ERROR E0102: undefined identifier 'weight'
            x = weight + 1; //~ ERROR E0102: undefined identifier 'weight'
            x = weight(); //~ ERROR E0202: incorrect argument count for pure function 'weight': expected 1, found 0
            x = text; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
            top = 3; //~ ERROR E0206: cannot assign to constant 'top'
            weight(3); //~ ERROR E0201: nothing uses the value that 'weight' gives
            switch (x) { case top { } default { } } //~ ERROR E0214: the value of a `case` must be known here, but each test gives this constant its own value
            for (top in 0 ..< 3) { } //~ ERROR E0101: 'top' is already a constant; choose another name
            x = topp; //~ ERROR E0102: undefined identifier 'topp'
            x = wieght(3); //~ ERROR E0105: undefined function 'wieght'
        }
    }
    fun f(top: int) { } //~ ERROR E0101: parameter 'top' has the same name as a constant
}

test tcOne(n: int in [1, top]) where (n < top) {
    system { M };
    main M(n);
    define top = n;
    define text = "text";
}

test tcTwo(top: int in [1, 2]) { //~ ERROR E0101: test parameter 'top' has the same name as a constant
    system { M };
    main M(top);
}
