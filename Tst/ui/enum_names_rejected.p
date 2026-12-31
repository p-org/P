//@ mode: compile-fail

enum Color { RED, GREEN, NONE, RED } //~ ERROR E0101: duplicate enum element declaration 'RED'
enum Light { GREEN, YELLOW, NONE }

event eGo;

machine M {
    var any1: any;
    entry {
        var guess = NONE; //~ ERROR E0102: 'NONE' is a value of 'Color' and 'Light'
        var color: Color = YELLOW; //~ ERROR E0201: type mismatch: expected 'Color', found 'Light'
        any1 = GREEN; //~ ERROR E0102: 'GREEN' is a value of 'Color' and 'Light'
        print format("{0}", NONE); //~ ERROR E0102: 'NONE' is a value of 'Color' and 'Light'
        assert NONE == GREEN; //~ ERROR E0102: 'NONE' is a value of 'Color' and 'Light'
        //~ ERROR E0102: 'GREEN' is a value of 'Color' and 'Light'
        color = Color.YELLOW; //~ ERROR E0102: enum 'Color' has no value 'YELLOW'
        color = Color.REDD; //~ ERROR E0102: enum 'Color' has no value 'REDD'
        color = Colour.RED; //~ ERROR E0102: undefined identifier 'Colour'
        color = Light.NONE; //~ ERROR E0201: type mismatch: expected 'Color', found 'Light'
        send this, NONE; //~ ERROR E0102: 'NONE' is a value of 'Color' and 'Light'
    }
}
