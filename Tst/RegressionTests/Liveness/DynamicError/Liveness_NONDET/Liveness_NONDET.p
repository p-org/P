// Liveness XYZ: "check failed"
// This is a simplest sample with NONDET in liveness
// - compare this XYZ with Correct\Liveness_FAIRNONDET

event UserEvent;
event Done;
event Loop;
event Waiting;
event Computing;

machine Main [buffer = queue] {
       start state WaitForUser
       {
            entry {
				announce Waiting;
				send this, UserEvent;
				}
            on UserEvent goto HandleEvent;
       }

       state HandleEvent
       {
            entry {
				announce Computing;
				if ($) {
					send this, Done;
				}
				else {
					send this, Loop;
				}
				//send this, Done;
				}			
            on Done goto WaitForUser;
			on Loop goto HandleEvent;
       }
}

spec WatchDog observes Computing, Waiting
{
      start cold state CanGetUserInput
      {
             on Waiting goto CanGetUserInput;
             on Computing goto CannotGetUserInput;
      }
	  hot state CannotGetUserInput
     {
             on Waiting goto CanGetUserInput;
             on Computing goto CannotGetUserInput;
     }
}

