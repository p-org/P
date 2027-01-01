//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

event eReq: int;
event eResp: int;

interface IService() receives eReq;

machine ServiceImpl receives eReq; sends eResp; {
    start state Ready {
        on eReq do (v: int) {
            assert v >= 0;
        }
    }
}

machine Client sends eReq; receives eResp; {
    start state Boot {
        entry {
            var svc: IService;
            svc = new IService();
            send svc, eReq, 7;
        }

        on eResp do (v: int) {
            assert v >= 0;
        }
    }
}

module ServiceMod = { ServiceImpl -> IService };
module RenamedService = rename ServiceImpl to IService in { ServiceImpl };
module ClientMod = { Client };
module FullSystem = compose ClientMod, ServiceMod;

test tcComposed {
  system FullSystem;
  main Client;
}
