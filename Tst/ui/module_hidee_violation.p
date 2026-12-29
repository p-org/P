//@ mode: compile-fail

event eSecret: int;
event ePublic: int;

machine InnerWorker receives eSecret; {
    start state Wait {
        on eSecret do (v: int) {
            assert v >= 0;
        }
    }
}

machine InnerMain receives; sends eSecret; {
    start state Boot {
        entry {
            var w: InnerWorker;
            w = new InnerWorker();
            send w, eSecret, 1;
        }
    }
}

machine External sends eSecret, ePublic; {
    start state Run {
        entry {
            var target: machine;
            target = this;
            send target, eSecret, 2;
            send target, ePublic, 3;
        }
    }
}

module PrivateMod = hidee eSecret in { InnerMain, InnerWorker };
module ExternalMod = { External };

test tcHideeViolation [main=InnerMain]: union PrivateMod, ExternalMod; //~ ERROR E0403: private event
