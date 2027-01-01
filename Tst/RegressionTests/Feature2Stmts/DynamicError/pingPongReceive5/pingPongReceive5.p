event ping: (sender: machine, id: int);
event pong: (id: int);

machine Main [buffer = queue] {
  var follower: machine;

  start state Init {
    entry {
      var id: int;
      follower = new Follower();
      id = 0;

      if (id == 0) {
        send follower, ping, (sender=this, id=id);
        print f"(first) {id}: ping sent";
        receive {
          case pong (rsp: (id: int)) {
              id = rsp.id*2;
              print f"(first) {id}: pong received";
         }
        }
      }
      assert (id == 2), f"expected id to be 2, got {id}";

      while(id < 4) {
        send follower, ping, (sender=this, id=id);
        print f"(inside) {id}: ping sent";
        receive {
            case pong (rsp: (id: int)) {
                id = rsp.id;
                print f"(inside) {id}: pong received";
           }
        }
        print f"(inside) {id}: done";
      }
      assert (id == 4), f"expected id to be 4, got {id}";

      send follower, ping, (sender=this, id=id);
      print f"(outside) {id}: ping sent";
      receive {
        case pong (rsp: (id: int)) {
            id = rsp.id;
            print f"(outside) {id}: pong received";
          }
      }

      assert (id != 5), f"expected id to be 5, got {id}"; // error
    }
  }
}

machine Follower [buffer = queue] {
  start state Init {
    on ping do (payload: (sender: machine, id: int)) {
      send payload.sender, pong, (id = payload.id+1,);
    }
  }
}
