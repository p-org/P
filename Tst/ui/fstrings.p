//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// The values between '{' and '}' can be anything, also strings, sets and maps.
const PLAIN = f"no values, {{braces}}, \"quotes\" and a \\";

event eText: string;

machine Main {
    var names: map[string, int] = {"a": 1, "}": 2};
    var last: string = f"";

    entry {
        var x: int = 3;
        last = f"{x}";
        last = f"{x + 1} of {names["a"]}{names["}"]}, {if (x > 1) "many" else "one"}";
        last = f"{{{x}}} { {1, x} } { {"a": 1} } {x in {1, 2}} é\n\t\\{x}";
        last = f"outer {f"inner {f"{x}"} {{"} {this}";
        last = f"{(1, x)} {(a = x, b = [x])} {names.size()} {Twice(f"{x}")}";
        send this, eText, f"{x}" + f"{x}";
        print f"now {last}";
        print f"now";
        assert last == f"{last}", f"not {last}";
    }
    on eText do (text) {
        assert text == "33", f"got {text}";
    }

    fun Twice(text: string): string {
        return f"{text}{text}";
    }
}

// A name that ends with 'f', and one that is just 'f'
fun f(f: int): int {
    return if (f > 0) f else -f;
}

test tcText {
    system { Main };
    main Main;
}
