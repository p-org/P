//@ mode: compile-fail

// The result is an option as soon as one side is one, so it is not a number or a condition.

machine Main {
    var m: map[int, int];
    var flag: option[bool];

    start state S {
        entry {
            var n: int;
            n = if (n > 0) m.get(1) else 2; //~ ERROR E0201: type mismatch: expected 'int', found 'option[int]'
            //~ HELP `if (var x = ..) { .. }` gives the value inside an option
            n = if (n > 0) 2 else m.get(1); //~ ERROR E0201: type mismatch: expected 'int', found 'option[int]'
            //~ HELP `if (var x = ..) { .. }` gives the value inside an option
            n = 1 + (if (n > 0) 2 else m.get(1)); //~ ERROR E0201: incompatible operand types 'int' and 'option[int]' for '+'
            n = if (n > 0) "a" else m.get(1); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
            //~ ERROR E0201: type mismatch: expected 'int', found 'option[int]'
            assert if (n > 0) true else m.get(1); //~ ERROR E0201: type mismatch: this has type 'option[int]', but the value before `else` has type 'bool'
            assert if (n > 0) true else flag; //~ ERROR E0201: type mismatch: expected 'bool', found 'option[bool]'
            //~ HELP `if (var x = ..) { .. }` gives the value inside an option
        }
    }
}

test tc {
    system { Main };
    main Main;
}
