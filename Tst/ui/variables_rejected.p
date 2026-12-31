//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

// A declaration in a block must not hide another name, needs a type, and ends with its block.

enum tKind { SMALL, LARGE }
event ePing: int;
event eDone;
param size: int;

fun Void() {}

machine Main {
    var count: int;
    var notConstant: int = size + 1; //~ ERROR E0214: the value of field 'notConstant' must be a constant
    var fromField: int = count; //~ ERROR E0214: the value of field 'fromField' must be a constant
    var called: int = One(); //~ ERROR E0214
    var chosen: bool = $; //~ ERROR E0214
    var nothing: machine = null; //~ ERROR E0214
    var part: (a: int, b: int) = (a = 1, b = count); //~ ERROR E0214
    var wrong: int = "text"; //~ ERROR E0201: expected 'int', found 'string'
    var unknown = nowhere; //~ ERROR E0102: undefined identifier 'nowhere'
    var LARGE: int = 3; //~ ERROR E0101: 'LARGE' is already an enum value
    var ok = 5;

    start state S {
        entry {
            ok = count;
            var count: int; //~ ERROR E0101: 'count' is already a field; choose another name
            var ok = 1; //~ ERROR E0101: 'ok' is already a field
        }
        on ePing do (n: int) {
            var old: int;
            old = n;
            var n: int; //~ ERROR E0101: 'n' is already a parameter
            var old = 2; //~ ERROR E0101: 'old' is already a variable
            var ePing = 1; //~ ERROR E0101: 'ePing' is already an event
            var SMALL = 1; //~ ERROR E0101: 'SMALL' is already an enum value
            var size = 1; //~ ERROR E0101: 'size' is already a global param
            var x, x: int; //~ ERROR E0101: 'x' is already a variable
            if (old == 1) {
                var old = "a"; //~ ERROR E0101: 'old' is already a variable
                var inner = 1;
            }
            inner = 2; //~ ERROR E0102: undefined variable 'inner'
            {
                later = 1; //~ ERROR E0102: undefined variable 'later'
                var later = 2;
                later = 3;
            }
            var self1 = self1 + 1; //~ ERROR E0102: undefined identifier 'self1'
            var none1 = null; //~ ERROR E0201: this gives 'none1' no type
            var void1 = Void(); //~ ERROR E0201: this gives 'void1' no type
            var typed: int = true; //~ ERROR E0201: expected 'int', found 'bool'
            var text = "a";
            text = 5; //~ ERROR E0201: expected 'string', found 'int'
        }
        on eDone do {
            var m = 1;
            receive {
                case ePing: (n: int) {
                    n = m;
                    var m = 2; //~ ERROR E0101: 'm' is already a variable
                    var inCase = 3;
                }
            }
            inCase = 4; //~ ERROR E0102: undefined variable 'inCase'
        }
    }

    fun One(): int { return 1; }
}

fun Second(): int { //~ ERROR E0207: not all code paths
    var result = 1;
    if (result == 1) {
        var early = 2;
        return early;
    }
}
