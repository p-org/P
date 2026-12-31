//@ mode: compile-fail

// A missing `;` at the end of a line is reported there, and the parser goes on as if it was there:
// all other mistakes are found, and nothing else is reported.

event eGo: int //~ ERROR E0011: expected ';' at the end of this line
event eNo;
const N = 3 //~ ERROR E0011: expected ';' at the end of this line
const M: int //~ ERROR E0011: expected ';' at the end of this line
type Row = (a: int, b: bool) //~ ERROR E0011: expected ';' at the end of this line

machine Main {
    var x: int // why
    //~ ERROR E0011: expected ';' at the end of this line
    var s: seq[int]
        = [1, 2] //~ ERROR E0011: expected ';' at the end of this line
    start state S {
        entry {
            x = 1 //~ ERROR E0011: expected ';' at the end of this line
            s.append(x) //~ ERROR E0011: expected ';' at the end of this line

            // The next line belongs to this one.
            x = x
                + 1 //~ ERROR E0011: expected ';' at the end of this line
            if (x > 1) x = 2 //~ ERROR E0011: expected ';' at the end of this line
            else x = 3;
            x = x + ; //~ ERROR E0010: expected expression, found ';'
            send this, eNo //~ ERROR E0011: expected ';' at the end of this line
            raise eGo, 1 } //~ ERROR E0011: expected ';', found '}'
        on eGo do Handle //~ ERROR E0011: expected ';' at the end of this line
        ignore eNo //~ ERROR E0011: expected ';' at the end of this line
    }
    fun Handle(n: int) {
        if (n > 0) {
            return //~ ERROR E0011: expected ';' at the end of this line
        }
        x = n y = 3; //~ ERROR E0011: expected ';', found identifier 'y'
    }
}

test tc {
    system { Main } //~ ERROR E0011: expected ';' at the end of this line
    main Main //~ ERROR E0011: expected ';' at the end of this line
}
invariant a: true //~ ERROR E0011: expected ';' at the end of this line
