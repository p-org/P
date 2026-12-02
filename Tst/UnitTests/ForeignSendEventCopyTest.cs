using System;
using System.Collections.Generic;
using NUnit.Framework;
using PChecker;
using PChecker.Runtime.Events;
using PChecker.Runtime.StateMachines;
using PChecker.Runtime.Values;
using PChecker.SystematicTesting;
using UnitTests.Runners;
using TestAttribute = NUnit.Framework.TestAttribute;

namespace UnitTests
{
    /// <summary>
    /// <see cref="StateMachine.SendEvent"/> defers the send until the action returns, so the event it
    /// delivers must not be the caller's own: the caller may still change that event (here, its payload)
    /// after the call. This holds for an event without a payload too.
    /// </summary>
    [TestFixture]
    public class ForeignSendEventCopyTest
    {
        private static int delivered;
        private static int deliveredWithPayload;

        /// <summary>An event that is sent without a payload.</summary>
        private class eBare : Event
        {
        }

        private class Receiver : StateMachine
        {
            public Receiver()
            {
                receives.Add(nameof(eBare));
            }

            private void OnBare(Event e)
            {
                delivered++;
                if (e.Payload != null)
                {
                    deliveredWithPayload++;
                }
            }

            [Start]
            [OnEventDoAction(typeof(eBare), nameof(OnBare))]
            private class Init : State
            {
            }
        }

        /// <summary>Sends a payloadless event, then gives the caller's own event a payload.</summary>
        private class Sender : StateMachine
        {
            public Sender()
            {
                sends.Add(nameof(eBare));
            }

            private void Entry(Event e)
            {
                var target = (PMachineValue)e.Payload;
                var ev = new eBare();
                SendEvent(target, ev);
                ev.Payload = new PInt(5);
            }

            [Start]
            [OnEntry(nameof(Entry))]
            private class Init : State
            {
            }
        }

        [Test]
        public void ChangingTheCallersEventAfterSendDoesNotChangeTheDeliveredEvent()
        {
            TestReport report;
            lock (PCheckerRunner.CheckerLock)
            {
                delivered = 0;
                deliveredWithPayload = 0;
                var configuration = CheckerConfiguration.Create()
                    .WithTestingIterations(20)
                    .WithMaxSchedulingSteps(1000)
                    .WithRandomGeneratorSeed(1)
                    .WithRandomStrategy();
                var engine = TestingEngine.Create(configuration, runtime =>
                {
                    var receiver = runtime.CreateStateMachine(typeof(Receiver));
                    var target = new PMachineValue(receiver, new List<string> { nameof(eBare) });
                    runtime.CreateStateMachine(typeof(Sender), new Event(target));
                });
                engine.Run();
                report = engine.TestReport;
            }

            Assert.That(report.BugReports, Is.Empty);
            Assert.That(report.InternalErrors, Is.Empty);
            Assert.That(delivered, Is.GreaterThan(0), "the event must be delivered, or this test checks nothing");
            Assert.That(deliveredWithPayload, Is.EqualTo(0),
                "the receiver got the caller's event, which gained a payload after the send");
        }
    }
}
