//@ mode: compile-fail

machine Main {
    var names: map[string, int];
    entry {
        var x: int;
        var s: string;
        s = f"a {x"; //~ ERROR E0004: this `{` has no `}` after it
        s = f"a {"; //~ ERROR E0004: this `{` has no `}` after it
        s = f"a { "; //~ ERROR E0004: this `{` has no `}` after it
        s = f"a {x"; s = f"b {x}"; //~ ERROR E0004: this `{` has no `}` after it
        s = f"a {}"; //~ ERROR E0004: there is no value between `{` and `}`
        s = f"a {  } b {x}"; //~ ERROR E0004: there is no value between `{` and `}`
        s = f"a } b } c"; //~ ERROR E0004: this `}` has no `{` before it
        //~ ERROR E0004: this `}` has no `{` before it
        s = f"a \{x\}"; //~ ERROR E0004: a `\` does not turn a brace into text
        //~ ERROR E0004: a `\` does not turn a brace into text
        s = f"a {names[\"k\"]} b"; //~ ERROR E0004: unexpected `\` in a value
        s = f"a {x // y}"; //~ ERROR E0004: a value in a string cannot contain a comment
        s = f"a {x /* y */} b"; //~ ERROR E0004: a value in a string cannot contain a comment
        s = f"a {f"b {"} c"; //~ ERROR E0004: this `{` has no `}` after it
        s = f"a {f"b {} "} c"; //~ ERROR E0004: there is no value between `{` and `}`
        s = f"a {"b} {x} c";
        //~ ERROR E0004: this `{` has no `}` after it
        s = f"a {x:5} b"; //~ ERROR E0010: a value in a string has no format after it
        s = f"a {x + } b"; //~ ERROR E0010: expected expression, found '}'
        s = f"a {x) + 1} b"; //~ ERROR E0010: expected '}', found ')'
        s = f"a {x; x} b"; //~ ERROR E0004: this `{` has no `}` after it
        s = f"{f"{f"{f"{f"{f"{f"{f"{f"{x}"}"}"}"}"}"}"}"}"; //~ ERROR E0004: too many strings inside each other
        s = f"no end {x};
        //~ ERROR E0003: unterminated string literal
        s = format(f"{x} {0}", x); //~ ERROR E0010: `f"..."` already has its values; write it without `format`
    }
    fun NoEnd(): string {
        return format(f"no end);
        //~ ERROR E0003: unterminated string literal
        //~ ERROR E0010: `f"..."` already has its values; write it without `format`
    }
}
