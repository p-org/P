using System;
using System.Collections.Generic;
using System.Runtime.CompilerServices;
using NUnit.Framework;
using PChecker.Generator.Object;
using PChecker.SystematicTesting.Operations;
using PChecker.SystematicTesting.Strategies.Probabilistic;

namespace UnitTests
{
    /// <summary>
    /// A strategy outlives the schedules it explores, and the feedback strategy keeps the
    /// schedulers of the schedules it saves. Once a schedule is over, a scheduler must not keep
    /// its operations, which reach its state machines and runtime, alive.
    /// </summary>
    [TestFixture]
    public class SchedulerRetentionTest
    {
        private sealed class TestOperation : AsyncOperation
        {
            private readonly ulong id;

            internal TestOperation(ulong id)
            {
                this.id = id;
                OnEnabled();
            }

            public override ulong Id => id;

            public override string Name => $"op{id}";
        }

        private static ControlledRandom Random() => new ControlledRandom(new System.Random(0));

        // Takes one scheduling step over new operations, ends the schedule, and returns weak
        // references to the operations. Not inlined, so no local of it keeps them alive.
        [MethodImpl(MethodImplOptions.NoInlining)]
        private static List<WeakReference> StepAndEnd(Func<AsyncOperation, List<AsyncOperation>, bool> step, Action end)
        {
            var ops = new List<AsyncOperation>();
            for (ulong id = 0; id < 4; id++)
            {
                ops.Add(new TestOperation(id));
            }

            Assert.IsTrue(step(ops[0], ops));
            end();
            return ops.ConvertAll(op => new WeakReference(op));
        }

        private static void AssertCollected(List<WeakReference> refs)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
            Assert.IsTrue(refs.TrueForAll(r => !r.IsAlive), "the scheduler kept operations of a finished schedule");
        }

        [Test]
        public void FeedbackRandomSchedulerKeepsNoOperation()
        {
            IScheduler scheduler = new RandomScheduler(Random());
            AssertCollected(StepAndEnd((cur, ops) => scheduler.GetNextOperation(cur, ops, out _),
                () => scheduler.PrepareForNextIteration()));
            GC.KeepAlive(scheduler);
        }

        [Test]
        public void FeedbackPCTSchedulerKeepsNoOperation()
        {
            IScheduler scheduler = new PCTScheduler(2, 10, Random());
            AssertCollected(StepAndEnd((cur, ops) => scheduler.GetNextOperation(cur, ops, out _),
                () => scheduler.PrepareForNextIteration()));
            GC.KeepAlive(scheduler);
        }

        [Test]
        public void FeedbackPOSSchedulerKeepsNoOperation()
        {
            IScheduler scheduler = new POSScheduler(Random());
            AssertCollected(StepAndEnd((cur, ops) => scheduler.GetNextOperation(cur, ops, out _),
                () => scheduler.PrepareForNextIteration()));
            GC.KeepAlive(scheduler);
        }

        [Test]
        public void RandomStrategyKeepsNoOperation()
        {
            var strategy = new RandomStrategy(100, Random());
            AssertCollected(StepAndEnd((cur, ops) => strategy.GetNextOperation(cur, ops, out _),
                () => strategy.PrepareForNextIteration()));
            GC.KeepAlive(strategy);
        }

        [Test]
        public void ProbabilisticRandomStrategyKeepsNoOperation([Values(0, 5)] int coinFlips)
        {
            var strategy = new ProbabilisticRandomStrategy(100, coinFlips, Random());
            AssertCollected(StepAndEnd((cur, ops) => strategy.GetNextOperation(cur, ops, out _),
                () => strategy.PrepareForNextIteration()));
            GC.KeepAlive(strategy);
        }

        [Test]
        public void PCTStrategyKeepsNoOperation()
        {
            var strategy = new PCTStrategy(100, 2, Random());
            AssertCollected(StepAndEnd((cur, ops) => strategy.GetNextOperation(cur, ops, out _),
                () => strategy.PrepareForNextIteration()));
            GC.KeepAlive(strategy);
        }
    }
}
