//@ mode: compile-fail

// What `option[T]` does not allow.

event eOpt: option[int];
event eAny: any;
event eTwo: (option[int], int);

const TWICE: option[option[int]] = none; //~ ERROR E0201: an option cannot hold another option

type Wrapped = option[int];

machine M {
    var a: option[any]; //~ ERROR E0201: an option cannot hold 'any' or 'data': its value must have a known type
    var b: option[data]; //~ ERROR E0201: an option cannot hold 'any' or 'data': its value must have a known type
    var c: option[Wrapped]; //~ ERROR E0201: an option cannot hold another option
    var x: option[int];
    var n: int;
    var m: map[int, int];
    var o: map[int, option[int]];
    var s: seq[option[int]];
    var plain: seq[int];
    var who: machine;

    start state S {
        entry {
            var untyped = none; //~ ERROR E0201: 'none' does not say what the option can hold, and nothing else here does
            var either = if (n == 1) none else 3; //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
            var anything: any;
            n = x; //~ ERROR E0201: type mismatch: expected 'int', found 'option[int]'
            n = none; //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
            who = none; //~ ERROR E0201: 'none' is an empty option, but the type here is 'machine'
            n = x + 1; //~ ERROR E0201: incompatible operand types 'option[int]' and 'int' for '+'
            x = "a"; //~ ERROR E0201: type mismatch: expected 'option[int]', found 'string'
            s = plain; //~ ERROR E0201: type mismatch: expected 'seq[option[int]]', found 'seq[int]'
            anything = x; //~ ERROR E0201: type mismatch: expected 'any', found 'option[int]'
            anything = none; //~ ERROR E0201: 'none' is an empty option, but the type here is 'any'
            n = x.value(1); //~ ERROR E0202: 'value' takes 0 arguments, found 1
            n = x.getOr("a"); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
            n = x.getOr(); //~ ERROR E0202: 'getOr' takes 1 argument, found 0
            n = x.unwrap(); //~ ERROR E0211: 'option[int]' has no method 'unwrap'
            if (x.isSome()) { } //~ ERROR E0211: 'option[int]' has no method 'isSome'
            x.value(); //~ ERROR E0211: nothing uses the value that 'value' gives
            n = n.value(); //~ ERROR E0211: 'int' has no methods; a seq, a set, a map and an option have them
            x = o.get(1); //~ ERROR E0211: 'get' with one argument gives an option, but an option cannot hold another option
            x = m.get("a"); //~ ERROR E0201: type mismatch: expected 'int', found 'string'
            n = m.get(1); //~ ERROR E0201: type mismatch: expected 'int', found 'option[int]'
            n = m.get(); //~ ERROR E0202: 'get' takes 1 or 2 arguments, found 0
            if (n == none) { } //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
            if (x == "a") { } //~ ERROR E0201: incomparable types 'option[int]' and 'string'
            if (none == none) { } //~ ERROR E0201: 'none' does not say what the option can hold, and nothing else here does
            if ("a" in s) { } //~ ERROR E0201: incompatible element type 'string' for 'in' on 'seq[option[int]]'
            if (var v = n) { } //~ ERROR E0201: `if (var v = ..)` looks into an option, but this has type 'int'
            if (var v = n == 1) { } //~ ERROR E0201: `if (var v = ..)` looks into an option, but this has type 'bool'
            if (var v = none) { } //~ ERROR E0201: 'none' does not say what the option can hold, and nothing else here does
            if (var v = x) { v = 3; } //~ ERROR E0206: 'v' is a copy of the value in the option and cannot be changed; copy it first, with 'var copy = v;'
            if (var v = x) { n = v; } else { n = v; } //~ ERROR E0102: undefined identifier 'v'
            n = v; //~ ERROR E0102: undefined identifier 'v'
            if (var x = x) { } //~ ERROR E0101: 'x' is already a field; choose another name
            send this, eOpt, "a"; //~ ERROR E0201: type mismatch: expected 'option[int]', found 'string'
            send this, eAny, x; //~ ERROR E0201: type mismatch: expected 'any', found 'option[int]'
            send who, eTwo, (none, none); //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
            switch (x) { case none { } } //~ ERROR E0216: a `switch` on 'option[int]' needs a `default`
            switch (n) { case none { } default { } } //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
        }
        on eOpt do (p: int) { } //~ ERROR E0201: type mismatch: handler expects 'int', but event payload has type 'option[int]'
    }
}

invariant value: forall (m: M) :: m.x != none ==> m.x.value() > 0; //~ ERROR E0211: 'value' can fail, so it cannot be used here
invariant typed: forall (m: M) :: m.n == none; //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
