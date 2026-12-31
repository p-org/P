//@ mode: compile-fail
//@ verify-lsp: true

// `announce` counts as sending, so a `sends` list limits it too.

event eAllowed;
event eOther;

machine Quiet
sends eAllowed;
{
    start state S {
        entry {
            announce eAllowed;
            announce eOther; //~ ERROR E0313: machine 'Quiet' sends event 'eOther' which is not in its sends list
        }
    }
}
