// Gap-closing fixture: exercises compose, union, hidee, hidei, rename, assert, and M -> I bindings.

event eReq: int;
event eResp: int;
event eInternal;

interface IServer() receives eReq;
interface IClient() receives eResp;
interface IClientRenamed() receives eResp;

machine ServerImpl receives eReq, eInternal; sends eResp, eInternal; {
  start state Ready {
    on eReq do (x: int) {
      send this, eInternal;
    }
    on eInternal do {
      // internal step
    }
  }
}

machine ClientImpl receives eResp; sends eReq; {
  var srv: IServer;
  start state Init {
    entry {
      srv = new IServer();
      send srv, eReq, 1;
    }
    on eResp do (v: int) {
      assert v >= 0;
    }
  }
}

spec AlwaysNonNegative observes eReq {
  start state S {
    on eReq do (x: int) {
      assert x >= 0;
    }
  }
}

module MServer = hidee eInternal in { ServerImpl -> IServer };
module MClient = { ClientImpl -> IClient };
module MSystem = union MServer, MClient;
module MRenamed = rename IClient to IClientRenamed in MClient;
module MHiddenI = hidei IServer in MSystem;

test tcModuleAlgebra [main=ClientImpl]:
  assert AlwaysNonNegative in (compose MServer, MClient);
