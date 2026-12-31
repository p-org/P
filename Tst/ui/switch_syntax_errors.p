//@ mode: compile-fail

enum Color { RED, GREEN }

machine M {
    var n: int;
    entry {
        switch (n) {} //~ ERROR E0010: a `switch` needs at least one `case`
        switch (n) { default {} } //~ ERROR E0010: a `switch` needs at least one `case`
        switch (n) { case 1: {} default: {} } //~ ERROR E0010: a `case` has no ':'; put its statements in '{' and '}'
        switch (n) { case 1: n = 2; default {} } //~ ERROR E0010: a `case` has no ':'; put its statements in '{' and '}'
        n = 3;
    }
    fun Later() {
        switch (n) { default {} case 1 {} } //~ ERROR E0010: `default` is the last part of a `switch`
        switch (n) { case 1 {} default {} default {} } //~ ERROR E0010: `default` is the last part of a `switch`
        switch (n) { case 1 n = 2; } //~ ERROR E0010: expected '{', found identifier
    }
    fun After() {
        switch (n) { case {} } //~ ERROR E0010: expected '{', found '}'
    }
}
