using PChecker.Runtime.StateMachines;
using PChecker.Runtime.Values;

namespace PImplementation
{
    public static partial class GlobalFunctions
    {
        // The sequence that foreign code keeps. Each call of ForeignKeep replaces it.
        private static PSeq held = new PSeq();

        public static PSeq ForeignKeep(PInt v, StateMachine machine)
        {
            held = new PSeq();
            held.Add(v);
            return held;
        }

        public static PSeq ForeignHeld(StateMachine machine) => held;
    }
}
