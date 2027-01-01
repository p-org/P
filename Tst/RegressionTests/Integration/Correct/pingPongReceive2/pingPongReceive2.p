event ping0: machine;
event ping1: machine;
event pong0;
event pong1;

machine Main [buffer = queue] {
  var Follower0: machine;
  var Follower1: machine;
  var count: int;

  start state Init {
    entry {
      Follower0 = new Follower();
      Follower1 = new Follower();
      debug(1);
      debug(2);
      assert(count == 38), f"count = {count}";
    }
  }

  fun debug(id: int) {
    send Follower0, ping1, this;
    print f"{id}: ping1 sent";
    receive {
        case pong1 {
            count = (count + 1) * id;
            print f"{id}: pong1 received";
            send Follower1, ping0, this;
            print f"{id}: ping0 sent";
            receive {
                case pong0 {
                    count = (count + 1) * id;
                    print f"{id}: pong0 received";
               }
            }
        }
    }
    count = (count + 1) * id;
    print f"{id}: done";
  }
}

machine Follower [buffer = queue] {
  start state Init {
    on ping0 do (sender: machine) {
      send sender, pong0;
    }
    on ping1 do (sender: machine) {
      send sender, pong1;
    }
  }
}
