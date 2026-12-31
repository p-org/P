//@ mode: compile-fail
//@ verify-lsp: true

// The usual checks, for handlers directly in the body.

event eGo;
event eOther;

machine Main {
    entry {}
    entry {} //~ ERROR E0304
    on eGo do {}
    on eGo do {} //~ ERROR E0304
    ignore eOther;
    defer eOther; //~ ERROR E0304

    fun leave() {
        goto S; //~ ERROR E0106
    }
}
