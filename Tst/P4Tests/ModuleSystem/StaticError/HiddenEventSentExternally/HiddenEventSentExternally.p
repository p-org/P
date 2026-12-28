// StaticError: hidee hides an event that is still required across a module composition boundary.

event eSecret;
interface ITarget() receives eSecret;

machine Target receives eSecret; {
  start state S { ignore eSecret; }
}

machine Caller sends eSecret; {
  start state S {
    entry {
      var t: ITarget;
      t = new ITarget();
      send t, eSecret;
    }
  }
}

module MTarget = hidee eSecret in { Target -> ITarget };
test tcHiddenEvent [main=Caller]: compose MTarget, { Caller };
