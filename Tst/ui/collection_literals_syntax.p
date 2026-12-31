//@ mode: compile-fail
// Each error leaves the rest of the block and the file intact.

machine Main {
    start state S {
        entry {
            var a = {1: 2, 3}; //~ ERROR E0010: write 'key: value' for every element of a map, or for none in a set
            var b = {1, 2: 3}; //~ ERROR E0010: write 'key: value' for every element of a map
            var c = {1 2}; //~ ERROR E0010: expected ',' or '}', found integer literal
            var d = [1 2]; //~ ERROR E0010: expected ',' or ']', found integer literal
            var e = {1: }; //~ ERROR E0010: expected expression, found '}'
            var f = {1, , 2}; //~ ERROR E0010: expected expression, found ','
            var g = [,]; //~ ERROR E0010: expected expression, found ','
            var h = {{1}: {2 3}}; //~ ERROR E0010: expected ',' or '}', found integer literal
            var i = {1, 2; //~ ERROR E0010: expected ',' or '}', found ';'
            var j = [1; //~ ERROR E0010: expected ',' or ']', found ';'
            [1, 2].append(3); //~ ERROR E0010: expected statement, found '['
            j = ; //~ ERROR E0010: expected expression, found ';'
        }
    }

    fun F() {
        = //~ ERROR E0010
    }
}
