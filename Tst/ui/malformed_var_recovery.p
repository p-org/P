//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

// A malformed `var` at the start of a body gives one error, and parsing goes on after it.

event ePing: int;

machine Node {
    var count: int;

    start state Init {
        entry {
            var a: ; //~ ERROR E0010: expected type
            var b: int, c: int; //~ ERROR E0011: expected ';', found ','
            var d int; //~ ERROR E0010: expected ':'
            var e: int //~ ERROR E0011: expected ';' at the end of this line
            var f: int;
            count = 1;
        }
        on ePing do (v: int) {
            var g: seq[int; //~ ERROR E0010: expected ']'
            count = v;
        }
    }

    state Done {
        entry {
            count = ; //~ ERROR E0010: expected expression
        }
    }
}

fun helper(): int {
    var x: int = ; //~ ERROR E0010: expected expression
    var y; //~ ERROR E0010: expected ':' and a type, or '=' and a value
    var z, w: int = 3; //~ ERROR E0010: only one variable can get a value here
    x = 4;
    return x;
}
