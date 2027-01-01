// P semantics XYZ: two machines, "send", "raise" with payload for non-constant event expressions

event E1;
event E2 : bool;

machine Main [buffer = queue] {
    var XYZ: bool;
	var mac: machine;
	var ev1: event;
	var ev2: event;
	var ev3: int;
    start state Real1_Init {
        entry {
			mac = new Real2();


			ev1 = E1;			
			raise ev1;  		
        } 	
        on E1 do Action1;
		on idle goto Real1_S1;
        exit {
			ev2 = E2;
            send mac, ev2, XYZ;			
		}
	}
	state Real1_S1 {
	}
    fun Action1() {
		XYZ = true;
    }
	
}
machine Real2 [buffer = queue] {
	var pl: bool;
	start state Real2_Init {
		entry {	
		}
		on E2 do (payload: bool) {
			
			
				Action2(payload);
			
			
			
		}
	}
	fun Action2(payload: bool) {
		assert(payload == false);  //fails
    }
}
