using PChecker.Runtime.StateMachines;
using PChecker.Runtime.Values;

namespace PImplementation
{
    public static partial class GlobalFunctions
    {
        public static void ForeignSendAndChange(PMachineValue r, StateMachine machine)
        {
            var sent = new PSeq();
            machine.SendEvent(r, new eSeq(sent));
            sent.Add((PInt)1);

            // Changing the payload through the event that was sent, after it was sent, must not reach the
            // target or monitors. The same event is sent twice, so each send must get its own copy.
            var viaEvent = new eSeq(new PSeq());
            machine.SendEvent(r, viaEvent);
            machine.SendEvent(r, viaEvent);
            ((PSeq)viaEvent.Payload).Add((PInt)4);

            var announced = new PSeq();
            machine.Announce(new eAnnounced(), announced);
            announced.Add((PInt)2);

            var created = new PSeq();
            machine.CreateInterface<I_Created>(machine, created);
            created.Add((PInt)3);
        }
    }
}
