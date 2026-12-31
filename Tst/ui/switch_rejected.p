//@ mode: compile-fail

enum Color { RED, GREEN, BLUE }
enum Light { GREEN, YELLOW }

machine M {
    var n: int;
    entry {
        var color: Color;
        var light: Light;
        switch (color) { case RED {} } //~ ERROR E0216: this `switch` has no `case` for 'GREEN', 'BLUE'
        switch (light) { case GREEN {} case Color.GREEN {} case YELLOW {} } //~ ERROR E0201: type mismatch: expected 'Light', found 'Color'
        switch (n) { case 1 {} } //~ ERROR E0216: a `switch` on 'int' needs a `default`
        switch (true) { case false {} } //~ ERROR E0216: this `switch` has no `case` for 'true'
        switch (true) { case true {} } //~ ERROR E0216: this `switch` has no `case` for 'false'
        switch (n) { case 1, 2 {} case 3, 1 {} default {} } //~ ERROR E0216: this value already has a `case`
        switch (n) { case 2 - 1 {} case 1 {} default {} } //~ ERROR E0216: this value already has a `case`
        switch (n) { case n {} default {} } //~ ERROR E0214: the value of a `case` must be a constant, such as a number, a string or an enum value
        switch (n) { case n + 1 {} default {} } //~ ERROR E0214: the value of a `case` must be a constant, such as a number, a string or an enum value
        switch (n) { case "one" {} default {} } //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        switch (n) { case 1 { break; } default {} } //~ ERROR E0208: a `case` ends by itself; remove this `break`
        switch (n) { case 1 {} default { n = 1; break; } } //~ ERROR E0208: a `case` ends by itself; remove this `break`
        switch (missing) { case 1 {} } //~ ERROR E0102: undefined identifier 'missing'
        switch (color) { case PURPLE {} default {} } //~ ERROR E0102: undefined identifier 'PURPLE'
        switch (this) { case this {} default {} } //~ ERROR E0214: the value of a `case` must be a constant, such as a number, a string or an enum value
        switch (n) { case 1 { undefined = 1; } default {} } //~ ERROR E0102: undefined variable 'undefined'
    }
    fun NotAlways(c: Color): int { //~ ERROR E0207: not all code paths in function 'NotAlways' return a value
        switch (c) {
            case RED { return 1; }
            case GREEN { n = 1; }
            case BLUE { return 1; }
        }
    }
}
