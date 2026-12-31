//@ mode: lint

// Without a 'check' in the file, nothing is said about specs that no test uses, or about machines
// in the module of a test that nothing creates.
event eGo;

machine Driver {
    entry {
        announce eGo;
    }
}

machine Idle {
    entry {}
}

spec Forgotten observes eGo {
    ignore eGo;
}

test tcOld [main = Driver]: { Driver, Idle };
