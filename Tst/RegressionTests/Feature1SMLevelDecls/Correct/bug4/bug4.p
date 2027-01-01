event x : (int, int);
event a;
event y;

machine Main [buffer = queue] {
		var id: machine;
		var part: map[int, int];
		start state S
		{
			entry {
				var container : machine;
				container = CREATECONTAINER();
				new M2(this);
				CreateSMR(container, (this, false, 0));
				receive {
					case x (payload: (int, int)) { part[payload.0] =  payload.1; }
				}
				CREATECONTAINER();
				CreateSMR(container, (this, false, 1));
			}
		}
		
		fun CREATECONTAINER() : machine {return null as machine;}
		fun CreateSMR(cont: machine, parameter : any) : machine
		{
			return null as machine;
		}
	}


	machine M2(payload: machine)
	{
		var id: machine;
		var part: map[int, int];
		start state S
		{
			entry {
				send payload, x, (0, 0);
			}
		}
	}
