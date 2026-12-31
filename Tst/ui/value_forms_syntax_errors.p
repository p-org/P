//@ mode: compile-fail

machine Main {
    var r: (x: int, y: int);
    entry {
        var x: int;
        x = if (x > 1) 2; //~ ERROR E0010: an `if` that gives a value needs an `else`
        x = if (x > 1) 2; else 3; //~ ERROR E0010: an `if` that gives a value needs an `else`
        x = if x > 1 2 else 3; //~ ERROR E0010: expected '(', found identifier
        x = if (x > 1) else 3; //~ ERROR E0010: expected expression, found 'else'
        x = 1 + if (x > 1) 2 else; //~ ERROR E0010: expected expression, found ';'
        x = x > 1 ? 2 : 3; //~ ERROR E0001: unexpected character '?'
        //~ ERROR E0011: expected ';', found integer literal
        r = r with x = 1; //~ ERROR E0010: write the new values in parentheses: `with (field = value)`
        r = r with (); //~ ERROR E0010: expected identifier, found ')'
        r = r with (x + 1); //~ ERROR E0010: expected '=', found '+'
        r = r with (x = ); //~ ERROR E0010: expected expression, found ')'
        r = r with (x = 1; //~ ERROR E0010: expected ')', found ';'
        r = r with { x = 1 }; //~ ERROR E0010: write the new values in parentheses: `with (field = value)`
        with (x = 1); //~ ERROR E0010: expected statement, found 'with'
        r with (x = 1).x = 3; //~ ERROR E0010: expected '=' or an operator such as '+=' after the variable, found 'with'
        if (x > 1) 1 else 2; //~ ERROR E0010: expected statement, found integer literal
        x = 1;
    }
}
