using System;
using System.Collections.Generic;
using System.Linq;
using NUnit.Framework;

namespace UnitTests
{
    /// <summary>
    /// Vector clocks are sparse: a clock stores entries only for its own machine and the machines
    /// it has heard from, so the clocks of a schedule do not take memory quadratic in the number
    /// of machines it creates. They must still order events as a dense clock does, which a
    /// dictionary model checks over random runs.
    /// </summary>
    [TestFixture]
    public class VectorTimeTest
    {
        [Test]
        public void ClockOfAMachineThatHearsFromNoOneHasOneEntry()
        {
            var clock = new VectorTime(1_000_000);
            clock.Increment();
            var copy = new VectorTime(clock);
            Assert.AreEqual(1, clock.EntryCount);
            Assert.AreEqual(1, copy.EntryCount);
            Assert.AreEqual("[StateMachine 1000000: 1]", copy.ToString());
        }

        [Test]
        public void MergeAddsTheEntriesItLacksAndKeepsItsOwn()
        {
            var a = new VectorTime(5);
            var b = new VectorTime(2);
            var c = new VectorTime(9);
            a.Increment();
            a.Increment();
            b.Increment();
            c.Increment();
            c.Increment();
            c.Increment();

            a.Merge(b);
            Assert.AreEqual(2, a.EntryCount);
            Assert.AreEqual("[StateMachine 2: 1, StateMachine 5: 2]", a.ToString());

            a.Merge(c);
            a.Increment();
            Assert.AreEqual(3, a.EntryCount);
            Assert.AreEqual("[StateMachine 2: 1, StateMachine 5: 3, StateMachine 9: 3]", a.ToString());
            Assert.AreEqual("[StateMachine 2: 1]", b.ToString(), "merging changed the merged clock");
        }

        [Test]
        public void CopiesAreIndependent()
        {
            var a = new VectorTime(1);
            a.Increment();
            var b = new VectorTime(a);
            b.Increment();
            var other = new VectorTime(7);
            other.Increment();
            b.Merge(other);

            Assert.AreEqual("[StateMachine 1: 1]", a.ToString());
            Assert.AreEqual("[StateMachine 1: 2, StateMachine 7: 1]", b.ToString());

            // Copies that share their ids take the maximum of each entry.
            var c = new VectorTime(a);
            a.Increment();
            c.Merge(a);
            Assert.AreEqual("[StateMachine 1: 2]", c.ToString());
            Assert.AreEqual(a, c);
        }

        [Test]
        public void MissingEntriesCountAsZero()
        {
            var a = new VectorTime(1);
            var b = new VectorTime(2);
            Assert.AreEqual(a, b);
            Assert.AreEqual(a.GetHashCode(), b.GetHashCode());
            Assert.AreEqual(0, a.CompareTo(b));

            b.Merge(new VectorTime(3));
            Assert.AreEqual(a, b);
            Assert.AreEqual(a.GetHashCode(), b.GetHashCode());
        }

        [Test]
        public void SnapshotOfASendHappensBeforeItsDelivery()
        {
            var sender = new VectorTime(1);
            sender.Increment();
            var sent = new VectorTime(sender);
            var receiver = new VectorTime(2);
            receiver.Merge(sent);
            receiver.Increment();
            var concurrent = new VectorTime(3);
            concurrent.Increment();

            Assert.AreEqual(-1, sent.CompareTo(receiver));
            Assert.AreEqual(1, receiver.CompareTo(sent));
            Assert.AreEqual(0, receiver.CompareTo(concurrent));
            Assert.AreEqual(0, concurrent.CompareTo(sent));
        }

        /// <summary>
        /// Runs random increments, sends and deliveries among a few machines with spread-out ids,
        /// and checks every clock against a dictionary that maps ids to times.
        /// </summary>
        [Test]
        public void AgreesWithADictionaryModel([Values(1, 2, 3, 4, 5)] int seed)
        {
            var random = new Random(seed);
            var machineIds = new[] { 0, 3, 4, 17, 250, 251, 4096 };
            var clocks = machineIds.Select(id => new VectorTime(id)).ToList();
            var models = machineIds.Select(id => new Dictionary<int, int>()).ToList();
            var inFlight = new List<(int target, VectorTime clock, Dictionary<int, int> model)>();

            for (var step = 0; step < 400; step++)
            {
                var m = random.Next(machineIds.Length);
                switch (random.Next(3))
                {
                    case 0:
                        clocks[m].Increment();
                        models[m][machineIds[m]] = Time(models[m], machineIds[m]) + 1;
                        break;
                    case 1:
                        clocks[m].Increment();
                        models[m][machineIds[m]] = Time(models[m], machineIds[m]) + 1;
                        inFlight.Add((random.Next(machineIds.Length), new VectorTime(clocks[m]),
                            new Dictionary<int, int>(models[m])));
                        break;
                    default:
                        if (inFlight.Count == 0)
                        {
                            break;
                        }

                        var index = random.Next(inFlight.Count);
                        var (target, clock, model) = inFlight[index];
                        inFlight.RemoveAt(index);
                        Check(clock, model, clocks[target], models[target]);
                        clocks[target].Merge(clock);
                        foreach (var (id, time) in model)
                        {
                            models[target][id] = Math.Max(Time(models[target], id), time);
                        }

                        break;
                }

                var a = random.Next(machineIds.Length);
                var b = random.Next(machineIds.Length);
                Check(clocks[a], models[a], clocks[b], models[b]);
            }
        }

        private static int Time(Dictionary<int, int> model, int id) => model.TryGetValue(id, out var time) ? time : 0;

        private static void Check(VectorTime a, Dictionary<int, int> modelA, VectorTime b, Dictionary<int, int> modelB)
        {
            Assert.AreEqual(Describe(modelA), a.ToString());
            Assert.AreEqual(Describe(modelB), b.ToString());

            var ids = modelA.Keys.Union(modelB.Keys).ToList();
            var less = ids.Any(id => Time(modelA, id) < Time(modelB, id));
            var greater = ids.Any(id => Time(modelA, id) > Time(modelB, id));
            var expected = less && !greater ? -1 : greater && !less ? 1 : 0;
            Assert.AreEqual(expected, a.CompareTo(b));
            Assert.AreEqual(-expected, b.CompareTo(a));
            Assert.AreEqual(!less && !greater, a.Equals(b));
            if (!less && !greater)
            {
                Assert.AreEqual(a.GetHashCode(), b.GetHashCode());
            }
        }

        private static string Describe(Dictionary<int, int> model) =>
            "[" + string.Join(", ", model.Where(kv => kv.Value != 0).OrderBy(kv => kv.Key)
                .Select(kv => $"StateMachine {kv.Key}: {kv.Value}")) + "]";
    }
}
