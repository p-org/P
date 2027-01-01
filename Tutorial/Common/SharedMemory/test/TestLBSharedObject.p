event doneInc;

machine User(payload_0: machine, payload_1: LBSharedObject) [buffer = queue] {
  start state Init {
    entry
    {
      var val: int;
      val = AcquireLock(payload_1, this) as int;
      ReleaseLock(payload_1, this, val+1);
      send payload_0, doneInc;
      raise halt;
    }
  }

}

machine TestDriver [buffer = queue] {
  var count: int;
  var sharedObj: LBSharedObject;
  start state Init {
    entry {
      var i : int;

      sharedObj = new LBSharedObject(1);
      // create 10 users
      while (i < 10)
      {
        new User(this, sharedObj);
        i = i + 1;
      }
    }
    on doneInc do {
      var val : int;
      count = count + 1;
      if(count == 10)
      {
        //assert that the value is 10
        val = AcquireLock(sharedObj, this) as int;
        assert val == 11, "Increment Didnt work!";
        ReleaseLock(sharedObj, this, val);
      }
    }
  }
}



test testLB_1 {
  system {User, TestDriver, LBSharedObject};
  main TestDriver;
}
