//This is a repro for a bug in static checking (corrected since):
//SUCCESS is deferred and there's a transition on SUCCESS in the same state
event PING : machine;
event PONG;
event SUCCESS;

machine Main [buffer = queue] {
    var server: machine;
	var XYZ: bool;
    start state Init {
        entry {
  	    server = new Server();
	    raise SUCCESS;   	
        }
		on PING do Action1;
    }

    state SendPing {
        entry {
	    send server, PING, this;
	    raise SUCCESS;
	}
		//error:
        on SUCCESS goto WaitPong;
		defer SUCCESS;                   //error
     }

     state WaitPong {
		on PONG do Action1;
     }
	
	 fun Action1() {
		XYZ = true;
    }
}

machine Server [buffer = queue] {
    start state WaitPing {
        on PING goto SendPong;
    }

    state SendPong {
		entry (payload: machine) {
			send payload, PONG;
			raise SUCCESS;		 	
		}
        on SUCCESS goto WaitPing;
    }
}
